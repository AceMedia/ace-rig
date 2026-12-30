//! Where the screens are in the room. Windows only knows a flat arrangement in pixels; this is
//! Ace Rig's own, in millimetres, and it never changes the Windows one.
//!
//! The room: x runs to the right, y up and z towards the person looking, with 0,0,0 at the
//! middle of the main screen as Windows has it. A screen is a flat panel with its middle at a
//! place, turned by three angles in degrees, and a real width and height. A screen nobody has
//! placed sits where the Windows arrangement puts it, flat on the wall at z = 0, so the room is
//! right enough to use before anybody touches it. A placed screen that is unplugged keeps its
//! entry for when it comes back.
//!
//! The arithmetic that looks through a panel is in `ui/space.js`, beside the scenes that use it.

use crate::monitors::Place;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

/// The size of a pixel on a screen nobody has measured: 96 to the inch.
pub const MM_PER_PIXEL: f64 = 25.4 / 96.0;
/// Where the person sits until they say: arm's length straight out from the main screen.
pub const EYE: [f64; 3] = [0.0, 0.0, 600.0];
/// How far anything may be from the middle of the room, in millimetres.
const FAR: f64 = 50_000.0;
/// The narrowest and widest a screen may be, in millimetres.
const WIDTHS: (f64, f64) = (50.0, 20_000.0);
/// More screens than a PC has, so a settings file cannot grow without end.
const MOST: usize = 32;

/// One screen's place in the room.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Panel {
    /// The screen's name when it was placed, to show while it is away.
    pub name: String,
    /// The middle of the screen, in millimetres.
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// Turned to the right about the upright, in degrees.
    pub yaw: f64,
    /// Leant back, in degrees.
    pub pitch: f64,
    /// Turned clockwise as looked at, in degrees.
    pub roll: f64,
    /// The lit picture's real width and height, in millimetres.
    pub width: f64,
    pub height: f64,
}

/// The room as it is kept: the screens somebody has placed, and where the person sits.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Space {
    /// Scenes that can are drawn as one scene across the screens.
    pub on: bool,
    pub eye: [f64; 3],
    /// By the lasting ids `monitors::places` gives.
    pub screens: BTreeMap<String, Panel>,
}

impl Default for Space {
    fn default() -> Self {
        Self { on: true, eye: EYE, screens: BTreeMap::new() }
    }
}

/// A screen with its place in the room, for the page and for the wallpaper.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Seen {
    pub id: String,
    /// Connected now.
    pub here: bool,
    /// Placed by the user. Otherwise it is where Windows has it.
    pub set: bool,
    pub main: bool,
    /// Where its width and height come from: "set" by the user, "screen" when the screen
    /// itself says how big it is, or "guessed" at 96 pixels to the inch.
    pub sized: &'static str,
    /// The pixels it has across and down. Nothing for a screen that is away.
    pub pixels: (i32, i32),
    /// The width and height the screen itself says it has, when it says.
    pub reports: Option<(f64, f64)>,
    #[serde(flatten)]
    pub panel: Panel,
}

/// Asked for a screen's real size by its id: the lit width and height in millimetres, when
/// the screen says. `reported` is the real one; tests have their own.
pub type Sizes<'a> = &'a dyn Fn(&str) -> Option<(f64, f64)>;

/// The lit size a screen gives in its own description of itself (its EDID), in millimetres.
/// The exact figures of its preferred picture are used when it has them, else the whole
/// centimetres of its summary. Nothing for a projector and others that give no size.
pub fn edid_size(edid: &[u8]) -> Option<(f64, f64)> {
    if edid.len() < 128 || edid[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
        return None;
    }
    // Some televisions, projectors and adapters put the picture's shape where the size goes:
    // 16 by 9 or 16 by 10, in one unit or another. Those are not sizes.
    let shape = |w: f64, h: f64| [(16.0, 9.0), (16.0, 10.0), (4.0, 3.0), (5.0, 4.0)].iter().any(|(a, b)| [10.0, 100.0].iter().any(|k| w == a * k && h == b * k));
    let fits = |w: f64, h: f64| (w >= WIDTHS.0 && h >= WIDTHS.0 && w <= 5000.0 && h <= 5000.0 && !shape(w, h)).then_some((w, h));
    // The first detailed timing: a pixel clock that is not zero marks it as one.
    let exact = (edid[54] != 0 || edid[55] != 0)
        .then(|| (f64::from(u16::from(edid[66]) | (u16::from(edid[68] >> 4) << 8)), f64::from(u16::from(edid[67]) | (u16::from(edid[68] & 0x0f) << 8))))
        .and_then(|(w, h)| fits(w, h));
    exact.or_else(|| fits(f64::from(edid[21]) * 10.0, f64::from(edid[22]) * 10.0))
}

/// Where Windows keeps what a screen says of itself, from the screen's lasting id
/// (`\\?\DISPLAY#maker#instance#{...}`).
fn edid_key(id: &str) -> Option<String> {
    let mut parts = id.trim_start_matches(r"\\?\").split('#');
    let (kind, maker, instance) = (parts.next()?, parts.next()?, parts.next()?);
    let plain = |s: &str| !s.is_empty() && s.len() < 100 && !s.contains(['\\', '/']);
    (kind.eq_ignore_ascii_case("DISPLAY") && plain(maker) && plain(instance)).then(|| format!(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{maker}\{instance}\Device Parameters"))
}

/// The size the connected screen with this id says it has. Read once for each screen and
/// remembered: it is asked for many times a second while a screen is being dragged.
pub fn reported(id: &str) -> Option<(f64, f64)> {
    static KNOWN: std::sync::Mutex<BTreeMap<String, Option<(f64, f64)>>> = std::sync::Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(size) = known.get(id) {
        return *size;
    }
    let size = edid_key(id).and_then(|key| read_edid(&key)).and_then(|bytes| edid_size(&bytes));
    if known.len() < 4 * MOST {
        known.insert(id.to_string(), size);
    }
    size
}

#[cfg(windows)]
fn read_edid(key: &str) -> Option<Vec<u8>> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let key = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(key, KEY_READ).ok()?;
    key.get_raw_value("EDID").ok().map(|v| v.bytes)
}

#[cfg(not(windows))]
fn read_edid(_key: &str) -> Option<Vec<u8>> {
    None
}

fn within(v: f64, low: f64, high: f64, or: f64) -> f64 {
    if v.is_finite() { v.clamp(low, high) } else { or }
}

/// An angle brought into -180 to 180.
fn turn(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let t = (v + 180.0).rem_euclid(360.0) - 180.0;
    if t == -180.0 && v > 0.0 { 180.0 } else { t }
}

impl Panel {
    pub fn tidy(&mut self) {
        for v in [&mut self.x, &mut self.y, &mut self.z] {
            *v = within(*v, -FAR, FAR, 0.0);
        }
        for v in [&mut self.yaw, &mut self.pitch, &mut self.roll] {
            *v = turn(*v);
        }
        self.width = within(self.width, WIDTHS.0, WIDTHS.1, WIDTHS.0);
        self.height = within(self.height, WIDTHS.0, WIDTHS.1, WIDTHS.0);
        self.name = self.name.chars().filter(|c| !c.is_control()).take(80).collect();
    }
}

impl Space {
    /// Checked before it is kept: every number finite and in range.
    pub fn tidy(&mut self) {
        for v in &mut self.eye {
            *v = within(*v, -FAR, FAR, 0.0);
        }
        self.screens.retain(|id, _| !id.is_empty() && id.len() <= 200);
        self.screens.values_mut().for_each(Panel::tidy);
        while self.screens.len() > MOST {
            self.screens.pop_last();
        }
    }

    /// Every screen with its place: the connected ones in the order Windows gives them, then
    /// the placed ones that are away.
    pub fn seen(&self, places: &[Place], sizes: Sizes) -> Vec<Seen> {
        let mut out: Vec<Seen> = places
            .iter()
            .zip(laid(places, sizes))
            .map(|(p, own)| {
                let kept = self.screens.get(&p.id);
                let mut panel = kept.cloned().unwrap_or(own);
                panel.name = p.name.clone();
                // A kept screen has a size of the user's only if it is neither what the screen
                // says nor the guess: moving a screen keeps its size as it was.
                let (reports, guess) = (said(p, sizes), guessed(p));
                let is = |size: (f64, f64)| (panel.width - size.0).abs() < 0.5 && (panel.height - size.1).abs() < 0.5;
                let sized = if reports.is_some_and(is) { "screen" } else if is(guess) { "guessed" } else { "set" };
                Seen { id: p.id.clone(), here: true, set: kept.is_some(), main: p.main, sized, pixels: (p.rect.2 - p.rect.0, p.rect.3 - p.rect.1), reports, panel }
            })
            .collect();
        for (id, panel) in &self.screens {
            if !places.iter().any(|p| &p.id == id) {
                out.push(Seen { id: id.clone(), here: false, set: true, main: false, sized: "set", pixels: (0, 0), reports: None, panel: panel.clone() });
            }
        }
        out
    }

    /// The place of the screen that fills `rect`, when the room is in use.
    pub fn at(&self, rect: (i32, i32, i32, i32), places: &[Place], sizes: Sizes) -> Option<Seen> {
        if !self.on {
            return None;
        }
        let id = &places.iter().find(|p| p.rect == rect)?.id;
        self.seen(places, sizes).into_iter().find(|s| &s.id == id)
    }
}

fn pixels(p: &Place) -> (f64, f64) {
    (f64::from(p.rect.2 - p.rect.0).max(1.0), f64::from(p.rect.3 - p.rect.1).max(1.0))
}

/// A screen's size when nothing says: a pixel is 1/96 inch.
fn guessed(p: &Place) -> (f64, f64) {
    (pixels(p).0 * MM_PER_PIXEL, pixels(p).1 * MM_PER_PIXEL)
}

/// The size a screen says it has, the way up it is now: a screen turned on its side in
/// Windows still reports itself lying down.
fn said(p: &Place, sizes: Sizes) -> Option<(f64, f64)> {
    let ((w, h), (pw, ph)) = (sizes(&p.id)?, pixels(p));
    Some(if (w > h) != (pw > ph) && w != h && pw != ph { (h, w) } else { (w, h) })
}

/// Where the Windows arrangement puts each screen: flat on the wall, with the middle of the
/// main screen as the middle of the room. A screen is as big as it says it is, or a pixel is
/// 1/96 inch when it does not say. Screens that touch in the Windows arrangement touch in the
/// room, whatever their sizes: each is hung on a neighbour that already has its place,
/// starting from the main screen.
pub fn laid(places: &[Place], sizes: Sizes) -> Vec<Panel> {
    let middle = |p: &Place| (f64::from(p.rect.0 + p.rect.2) / 2.0, f64::from(p.rect.1 + p.rect.3) / 2.0);
    let real: Vec<(f64, f64)> = places.iter().map(|p| said(p, sizes).unwrap_or_else(|| guessed(p))).collect();
    // How far apart two middles are along one line, the way between them measured half in the
    // one screen's pixels and half in the other's.
    let between = |pixels_apart: f64, a: (f64, f64), b: (f64, f64)| pixels_apart * (a.0 + b.0) / (a.1 + b.1);
    let first = places.iter().position(|p| p.main).unwrap_or(0);
    let mut at: Vec<Option<(f64, f64)>> = vec![None; places.len()];
    if let Some(spot) = at.get_mut(first) {
        *spot = Some((0.0, 0.0));
    }
    loop {
        let mut hung = false;
        for i in 0..places.len() {
            if at[i].is_some() {
                continue;
            }
            for j in 0..places.len() {
                let Some((jx, jy)) = at[j] else { continue };
                let (a, b) = (places[i].rect, places[j].rect);
                let ((ax, ay), (bx, by)) = (middle(&places[i]), middle(&places[j]));
                let ((apw, aph), (bpw, bph)) = (pixels(&places[i]), pixels(&places[j]));
                let (beside, stacked) = (a.1 < b.3 && b.1 < a.3, a.0 < b.2 && b.0 < a.2);
                // Along the shared edge the two keep their offset; across it they touch. Windows
                // counts down the screen, the room counts up.
                let y = jy - between(ay - by, (real[i].1, aph), (real[j].1, bph));
                let x = jx + between(ax - bx, (real[i].0, apw), (real[j].0, bpw));
                let (half_w, half_h) = ((real[i].0 + real[j].0) / 2.0, (real[i].1 + real[j].1) / 2.0);
                let spot = if beside && a.0 == b.2 {
                    Some((jx + half_w, y))
                } else if beside && a.2 == b.0 {
                    Some((jx - half_w, y))
                } else if stacked && a.1 == b.3 {
                    Some((x, jy - half_h))
                } else if stacked && a.3 == b.1 {
                    Some((x, jy + half_h))
                } else {
                    None
                };
                if spot.is_some() {
                    at[i] = spot;
                    hung = true;
                    break;
                }
            }
        }
        if !hung {
            break;
        }
    }
    places
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // One that touches nothing is measured straight from the main screen.
            let (x, y) = at[i].unwrap_or_else(|| {
                let ((ax, ay), (bx, by)) = (middle(p), middle(&places[first]));
                let ((apw, aph), (bpw, bph)) = (pixels(p), pixels(&places[first]));
                (between(ax - bx, (real[i].0, apw), (real[first].0, bpw)), -between(ay - by, (real[i].1, aph), (real[first].1, bph)))
            });
            let mut panel = Panel { name: p.name.clone(), x, y, width: real[i].0, height: real[i].1, ..Default::default() };
            panel.tidy();
            panel
        })
        .collect()
}
/// Settings that hold something else under this name still load, with the room as it comes.
pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Space, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(id: &str, rect: (i32, i32, i32, i32), main: bool) -> Place {
        Place { id: id.into(), name: format!("Screen {id}"), rect, work: rect, main }
    }

    /// A main screen, a touchscreen under it, one to its right and a tall one to its left that
    /// starts above the top of the others.
    fn desk() -> Vec<Place> {
        vec![
            place("main", (0, 0, 2560, 1440), true),
            place("touch", (350, 1440, 2270, 2160), false),
            place("right", (2560, 0, 4480, 1080), false),
            place("tall", (-2560, -609, 0, 2271), false),
        ]
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    /// No screen says how big it is.
    fn none(_: &str) -> Option<(f64, f64)> {
        None
    }

    /// What a screen says of itself, with the given sizes in it.
    fn edid(cm: (u8, u8), mm: Option<(u16, u16)>) -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        (e[21], e[22]) = cm;
        if let Some((w, h)) = mm {
            (e[54], e[55]) = (0x1d, 0x56);
            (e[66], e[67], e[68]) = (w as u8, h as u8, (((w >> 8) as u8) << 4) | (h >> 8) as u8);
        }
        e
    }

    #[test]
    fn a_screen_says_how_big_it_is() {
        assert_eq!(edid_size(&edid((60, 34), Some((597, 336)))), Some((597.0, 336.0)), "to the millimetre when it gives that");
        assert_eq!(edid_size(&edid((60, 34), None)), Some((600.0, 340.0)), "else in whole centimetres");
        assert_eq!(edid_size(&edid((0, 0), None)), None, "a projector gives nothing");
        assert_eq!(edid_size(&edid((52, 32), Some((16, 9)))), Some((520.0, 320.0)), "exact figures too small to be a screen are passed over for the summary");
        for shape in [edid((16, 9), None), edid((16, 9), Some((1600, 900))), edid((16, 10), Some((160, 100))), edid((0, 0), Some((1600, 900)))] {
            assert_eq!(edid_size(&shape), None, "the shape of the picture is not a size");
        }
        assert_eq!(edid_size(&edid((0, 0), Some((1771, 996)))), Some((1771.0, 996.0)), "a big television");
        assert_eq!(edid_size(&[0; 64]), None);
        let mut bad = edid((60, 34), None);
        bad[0] = 1;
        assert_eq!(edid_size(&bad), None);
        assert_eq!(edid_key(r"\\?\DISPLAY#GSM5BF5#7&2ea0abdb&0&UID264#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}").as_deref(), Some(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\GSM5BF5\7&2ea0abdb&0&UID264\Device Parameters"));
        assert_eq!(edid_key("main"), None);
        assert_eq!(edid_key(r"\\?\DISPLAY#..\x#y#{z}"), None);
    }

    #[test]
    fn a_screen_that_says_its_size_starts_at_that_size_and_still_touches_its_neighbours() {
        // The main screen is a 27 inch one and the tall one is denser; the others do not say.
        let says = |id: &str| match id {
            "main" => Some((597.0, 336.0)),
            "tall" => Some((440.0, 495.0)),
            _ => None,
        };
        let seen = Space::default().seen(&desk(), &says);
        let by = |id: &str| seen.iter().find(|s| s.id == id).unwrap();
        let (main, tall, touch, right) = (by("main"), by("tall"), by("touch"), by("right"));
        assert_eq!((main.sized, tall.sized, touch.sized, right.sized), ("screen", "screen", "guessed", "guessed"));
        assert_eq!((main.panel.width, main.panel.height, main.pixels), (597.0, 336.0, (2560, 1440)));
        assert!(near(touch.panel.width, 1920.0 * MM_PER_PIXEL));
        assert!(near(tall.panel.x + tall.panel.width / 2.0, -main.panel.width / 2.0), "the tall one still ends where the main one begins");
        assert!(near(right.panel.x - right.panel.width / 2.0, main.panel.width / 2.0));
        assert!(near(touch.panel.y + touch.panel.height / 2.0, -main.panel.height / 2.0), "and the one below still hangs from its bottom edge");
        // Moved but not sized, a screen still goes by what it says, or by the guess.
        let mut space = Space::default();
        space.screens.insert("main".into(), Panel { x: 40.0, width: 597.0, height: 336.0, ..Default::default() });
        space.screens.insert("touch".into(), Panel { z: 90.0, width: 1920.0 * MM_PER_PIXEL, height: 720.0 * MM_PER_PIXEL, ..Default::default() });
        // One placed before screens were asked their size keeps the old guess, and says so.
        space.screens.insert("tall".into(), Panel { width: 2560.0 * MM_PER_PIXEL, height: 2880.0 * MM_PER_PIXEL, ..Default::default() });
        let moved = space.seen(&desk(), &says);
        let by = |id: &str| moved.iter().find(|s| s.id == id).unwrap();
        assert_eq!((by("main").sized, by("touch").sized, by("tall").sized), ("screen", "guessed", "guessed"));
        assert_eq!((by("tall").reports, by("touch").reports), (Some((440.0, 495.0)), None));
        // Once placed it is as the user set it, whatever the screen says.
        let mut space = Space::default();
        space.screens.insert("main".into(), Panel { width: 700.0, height: 400.0, ..Default::default() });
        let placed = space.seen(&desk(), &says);
        assert_eq!((placed[0].sized, placed[0].panel.width), ("set", 700.0));
    }

    #[test]
    fn a_screen_nobody_placed_is_where_windows_has_it() {
        let seen = Space::default().seen(&desk(), &none);
        assert_eq!(seen.iter().map(|s| (s.id.as_str(), s.here, s.set)).collect::<Vec<_>>(), [("main", true, false), ("touch", true, false), ("right", true, false), ("tall", true, false)]);
        let main = &seen[0].panel;
        assert!(near(main.x, 0.0) && near(main.y, 0.0) && near(main.z, 0.0), "the main screen is the middle of the room");
        assert!(near(main.width, 2560.0 * MM_PER_PIXEL) && near(main.height, 1440.0 * MM_PER_PIXEL));
        // Under the main screen is down, which the room counts as less.
        let touch = &seen[1].panel;
        assert!(near(touch.x, (1310.0 - 1280.0) * MM_PER_PIXEL) && near(touch.y, -(1800.0 - 720.0) * MM_PER_PIXEL));
        // Left of the main screen is less x, and the screens meet edge to edge as in Windows.
        let tall = &seen[3].panel;
        assert!(near(tall.x + tall.width / 2.0, main.x - main.width / 2.0));
        assert!(near(tall.y, (720.0 - 831.0) * MM_PER_PIXEL));
        assert!(seen.iter().all(|s| s.panel.yaw == 0.0 && s.panel.pitch == 0.0 && s.panel.roll == 0.0 && s.panel.z == 0.0));
    }

    #[test]
    fn screens_in_a_row_touch_each_other_whatever_their_sizes() {
        // Three in a row, each 600 mm wide, the middle one with twice the pixels; and a small
        // one under the last, which touches only that.
        let row = vec![place("a", (0, 0, 1920, 1080), true), place("b", (1920, 0, 5760, 1080), false), place("c", (5760, 0, 7680, 1080), false), place("d", (5760, 1080, 7680, 2160), false)];
        let says = |id: &str| (id != "d").then_some((600.0, 337.5));
        let in_a_row = laid(&row, &says);
        assert!(near(in_a_row[1].x - 300.0, in_a_row[0].x + 300.0) && near(in_a_row[2].x - 300.0, in_a_row[1].x + 300.0), "{} {} {}", in_a_row[0].x, in_a_row[1].x, in_a_row[2].x);
        assert!(near(in_a_row[3].y + in_a_row[3].height / 2.0, in_a_row[2].y - in_a_row[2].height / 2.0), "the one below hangs from the one above it");
        // A screen turned on its side in Windows still says it is lying down.
        let turned = vec![place("a", (0, 0, 1080, 1920), true)];
        let lying = |_: &str| Some((597.0, 336.0));
        let seen = Space::default().seen(&turned, &lying);
        assert_eq!((seen[0].panel.width, seen[0].panel.height, seen[0].reports), (336.0, 597.0, Some((336.0, 597.0))));
        // One that touches nothing is still put somewhere sensible.
        let apart = vec![place("a", (0, 0, 1920, 1080), true), place("b", (3000, 0, 4920, 1080), false)];
        assert!(near(laid(&apart, &none)[1].x, 3000.0 * MM_PER_PIXEL));
    }

    #[test]
    fn a_placed_screen_keeps_its_place_and_one_that_is_away_keeps_its_entry() {
        let mut space = Space::default();
        space.screens.insert("right".into(), Panel { name: "Old name".into(), x: 900.0, z: 250.0, yaw: -35.0, width: 530.0, height: 300.0, ..Default::default() });
        space.screens.insert("projector".into(), Panel { name: "Projector".into(), x: 3000.0, yaw: -90.0, width: 2400.0, height: 1350.0, ..Default::default() });
        space.tidy();
        let seen = space.seen(&desk(), &none);
        let right = seen.iter().find(|s| s.id == "right").unwrap();
        assert!(right.set && right.here && right.panel.yaw == -35.0 && right.panel.x == 900.0);
        assert_eq!(right.panel.name, "Screen right", "a connected screen goes by the name it has now");
        let away = seen.last().unwrap();
        assert_eq!((away.id.as_str(), away.here, away.set, away.panel.name.as_str(), away.panel.width), ("projector", false, true, "Projector", 2400.0));
        // The wallpaper asks by the rectangle its window fills.
        assert_eq!(space.at((2560, 0, 4480, 1080), &desk(), &none).unwrap().id, "right");
        assert!(space.at((1, 2, 3, 4), &desk(), &none).is_none());
        space.on = false;
        assert!(space.at((2560, 0, 4480, 1080), &desk(), &none).is_none(), "nothing is drawn through the room while it is off");
    }

    #[test]
    fn numbers_are_kept_finite_and_in_range() {
        let mut space: Space = serde_json::from_str(r#"{"eye":[1e12,0,-1e12],"screens":{"a":{"x":1e9,"yaw":540,"pitch":-190,"roll":180,"width":1,"height":1e9},"":{"x":1}}}"#).unwrap();
        space.screens.get_mut("a").unwrap().y = f64::NAN;
        space.tidy();
        assert_eq!(space.eye, [FAR, 0.0, -FAR]);
        let a = &space.screens["a"];
        assert_eq!((a.x, a.y, a.yaw, a.pitch, a.roll, a.width, a.height), (FAR, 0.0, 180.0, 170.0, 180.0, WIDTHS.0, WIDTHS.1));
        assert_eq!(space.screens.len(), 1, "a screen with no id is dropped");
        let back: Space = serde_json::from_str(&serde_json::to_string(&space).unwrap()).unwrap();
        assert_eq!(back, space);
    }

    #[test]
    fn settings_from_before_or_with_something_odd_have_the_room_as_it_comes() {
        #[derive(Deserialize)]
        struct Holder {
            #[serde(default, deserialize_with = "lenient")]
            space: Space,
        }
        let none: Holder = serde_json::from_str("{}").unwrap();
        assert_eq!(none.space, Space::default());
        let odd: Holder = serde_json::from_str(r#"{"space":"sideways"}"#).unwrap();
        assert_eq!(odd.space, Space::default());
        let off: Holder = serde_json::from_str(r#"{"space":{"on":false}}"#).unwrap();
        assert!(!off.space.on && off.space.eye == EYE);
    }
}
