//! Pictures of the window buttons, drawn pixel by pixel for the size they are shown at, so they
//! are sharp at every scaling. All of it is Ace Rig's own drawing. The overlays on windows and
//! the preview on the page use the same pictures.

use crate::style::Paint;

/// (left, top, right, bottom).
pub type Rect = (i32, i32, i32, i32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Cassette,
    Traffic,
    /// Round grey buttons with thin symbols.
    Linux,
    /// Only the symbols, with a disc behind the one under the pointer.
    LinuxPlain,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Inactive {
    Same,
    Faded,
    Grey,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Buttons {
    pub kind: Kind,
    /// Percent of the height there is.
    pub size: u32,
    /// Symbols only while the pointer is on the buttons.
    pub on_hover: bool,
    /// Minimise, maximise, close. `Paint::Windows` is the style's own colour.
    pub colours: [Paint; 3],
    pub inactive: Inactive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Rest,
    Hover,
    Down,
    Disabled,
}

/// Everything a picture depends on. Places are inside the picture, in minimise, maximise,
/// close order. One that is None is not there.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub size: (i32, i32),
    pub scale: f32,
    pub places: [Option<Rect>; 3],
    pub states: [State; 3],
    /// The middle button makes a maximised window smaller again.
    pub restore: bool,
    /// The window in use.
    pub active: bool,
    /// The colour behind the buttons.
    pub behind: [u8; 3],
    pub accent: [u8; 3],
}

type Rgb = [f32; 3];

fn rgb(c: [u8; 3]) -> Rgb {
    c.map(|v| v as f32 / 255.0)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

const BLACK: Rgb = [0.0; 3];
const WHITE: Rgb = [1.0; 3];

fn light(c: Rgb) -> f32 {
    c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
}

/// Black or white ink, whichever is easier to see on `c`.
fn ink_on(c: Rgb) -> Rgb {
    if light(c) > 0.55 { rgb([0x1b, 0x1b, 0x1d]) } else { WHITE }
}

struct Canvas {
    size: (i32, i32),
    /// Red, green, blue, each already multiplied by the fourth, how solid it is.
    px: Vec<[f32; 4]>,
}

impl Canvas {
    fn dot(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x >= self.size.0 || y >= self.size.1 {
            return;
        }
        let a = a.min(1.0);
        let p = &mut self.px[(y * self.size.0 + x) as usize];
        for i in 0..3 {
            p[i] = c[i] * a + p[i] * (1.0 - a);
        }
        p[3] = a + p[3] * (1.0 - a);
    }

    /// Whole pixels, so its edges are always sharp.
    fn fill(&mut self, r: Rect, c: Rgb, a: f32) {
        for y in r.1..r.3 {
            for x in r.0..r.2 {
                self.dot(x, y, c, a);
            }
        }
    }

    /// Paints where `d`, the distance outside a shape, is below zero, with soft edges.
    fn shape(&mut self, r: Rect, c: Rgb, a: f32, d: impl Fn(f32, f32) -> f32) {
        for y in r.1..r.3 {
            for x in r.0..r.2 {
                self.dot(x, y, c, a * (0.5 - d(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0));
            }
        }
    }

    fn disc(&mut self, m: (f32, f32), r: f32, c: Rgb, a: f32) {
        let b = ((m.0 - r - 1.0) as i32, (m.1 - r - 1.0) as i32, (m.0 + r + 2.0) as i32, (m.1 + r + 2.0) as i32);
        self.shape(b, c, a, |x, y| (x - m.0).hypot(y - m.1) - r);
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), width: f32, c: Rgb, a: f32) {
        let b = ((from.0.min(to.0) - width - 1.0) as i32, (from.1.min(to.1) - width - 1.0) as i32, (from.0.max(to.0) + width + 2.0) as i32, (from.1.max(to.1) + width + 2.0) as i32);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let long = (dx * dx + dy * dy).max(0.0001);
        self.shape(b, c, a, |x, y| {
            let t = (((x - from.0) * dx + (y - from.1) * dy) / long).clamp(0.0, 1.0);
            (x - from.0 - dx * t).hypot(y - from.1 - dy * t) - width / 2.0
        });
    }

    /// A square ring of whole pixels.
    fn frame(&mut self, r: Rect, t: i32, c: Rgb, a: f32) {
        self.fill((r.0, r.1, r.2, r.1 + t), c, a);
        self.fill((r.0, r.3 - t, r.2, r.3), c, a);
        self.fill((r.0, r.1 + t, r.0 + t, r.3 - t), c, a);
        self.fill((r.2 - t, r.1 + t, r.2, r.3 - t), c, a);
    }

    /// Pixel art corners: cut in steps of `u`, on the sides asked for.
    fn stepped(&mut self, r: Rect, u: i32, steps: &[i32], left: bool, right: bool, c: impl Fn(i32, i32) -> Rgb, a: f32) {
        for y in r.1..r.3 {
            let near = (y - r.1).min(r.3 - 1 - y) / u;
            let cut = steps.get(near as usize).map_or(0, |s| s * u);
            for x in r.0 + if left { cut } else { 0 }..r.2 - if right { cut } else { 0 } {
                self.dot(x, y, c(x, y), a);
            }
        }
    }
}

/// The app's own pixel symbols, seven by seven: minimise, maximise, restore, close.
const GLYPHS: [[u8; 7]; 4] = [
    [0, 0, 0, 0, 0, 0b1111111, 0b1111111],
    [0b1111111, 0b1111111, 0b1000001, 0b1000001, 0b1000001, 0b1000001, 0b1111111],
    [0b0011111, 0b0010001, 0b1111101, 0b1111101, 0b1000111, 0b1000100, 0b1111100],
    [0b1000001, 0b1100011, 0b0110110, 0b0011100, 0b0110110, 0b1100011, 0b1000001],
];

struct Artist<'a> {
    c: Canvas,
    look: &'a Buttons,
    s: &'a Scene,
    /// The pointer is on one of them.
    busy: bool,
}

impl Artist<'_> {
    fn own(&self, i: usize) -> Option<Rgb> {
        match self.look.colours[i] {
            Paint::Accent => Some(rgb(self.s.accent)),
            Paint::Rgb(c) => Some(rgb(c)),
            _ => None,
        }
    }

    /// A button's colour once the window's own state is allowed for. The buttons of a window
    /// that is not in use wake up under the pointer.
    fn tone(&self, c: Rgb) -> Rgb {
        if self.look.inactive == Inactive::Grey && !self.s.active && !self.busy {
            return mix([light(c); 3], rgb(self.s.behind), 0.35);
        }
        c
    }

    fn solid(&self, i: usize) -> f32 {
        let window = if self.look.inactive == Inactive::Faded && !self.s.active && !self.busy { 0.5 } else { 1.0 };
        window * if self.s.states[i] == State::Disabled { 0.35 } else { 1.0 }
    }

    fn symbols(&self) -> bool {
        self.busy || !self.look.on_hover
    }

    /// The height the buttons get.
    fn height(&self) -> f32 {
        let all = self.s.places.iter().flatten().map(|r| r.3 - r.1).min().unwrap_or(0);
        all as f32 * self.look.size as f32 / 100.0
    }

    /// A thin symbol about `size` wide. Straight lines sit on whole pixels.
    fn symbol(&mut self, i: usize, m: (f32, f32), size: f32, c: Rgb, a: f32) {
        let t = (self.s.scale * 1.1).round().max(1.0) as i32;
        // As odd or even as the line, so that both can be in the middle.
        let n = ((size.round() as i32).max(4) - t) / 2 * 2 + t;
        let (x, y) = ((m.0 - n as f32 / 2.0).round() as i32, (m.1 - n as f32 / 2.0).round() as i32);
        match i {
            0 => self.c.fill((x, y + (n - t) / 2, x + n, y + (n - t) / 2 + t), c, a),
            1 if self.s.restore => {
                let d = (n / 4).max(t + 1);
                self.c.frame((x, y + d, x + n - d, y + n), t, c, a);
                self.c.fill((x + d, y, x + n, y + t), c, a);
                self.c.fill((x + n - t, y + t, x + n, y + n - d), c, a);
            }
            1 => self.c.frame((x, y, x + n, y + n), t, c, a),
            _ => {
                let (l, u, r, b) = (x as f32 + 0.5, y as f32 + 0.5, (x + n) as f32 - 0.5, (y + n) as f32 - 0.5);
                self.c.line((l, u), (r, b), t as f32 * 1.1, c, a);
                self.c.line((r, u), (l, b), t as f32 * 1.1, c, a);
            }
        }
    }

    fn cassette(&mut self) {
        let there: Vec<(usize, Rect)> = self.s.places.iter().enumerate().filter_map(|(i, p)| Some((i, (*p)?))).collect();
        let (Some(first), Some(last)) = (there.first(), there.last()) else { return };
        let h = self.height().round() as i32;
        let u = ((h as f32 / 17.0).floor() as i32).max(1);
        let gap = (3.0 * self.s.scale).round() as i32;
        let top = first.1 .1 + (first.1 .3 - first.1 .1 - h) / 2;
        let shell = (first.1 .0 + gap, top, last.1 .2 - gap, top + h);
        let dark = light(rgb(self.s.behind)) < 0.5;
        let solid = there.iter().map(|(i, _)| self.solid(*i)).fold(0.0, f32::max);
        let (rim, seat) = if dark { (mix(BLACK, WHITE, 0.45), rgb([9; 3])) } else { (rgb([0xa5; 3]), rgb([0x28; 3])) };
        self.c.stepped(shell, u, &[2, 1], true, true, |_, _| rim, solid);
        let hole = (shell.0 + u, shell.1 + u, shell.2 - u, shell.3 - u);
        self.c.stepped(hole, u, &[1], true, true, |_, _| seat, solid);

        let plain = if dark { rgb([0x45, 0x46, 0x4a]) } else { rgb([0xc9, 0xc9, 0xcc]) };
        let close = if dark { rgb([0xff, 0x54, 0x70]) } else { rgb([0xd0, 0x26, 0x45]) };
        let lip = 2 * u;
        for (n, &(i, r)) in there.iter().enumerate() {
            let (is_first, is_last) = (n == 0, n + 1 == there.len());
            let state = self.s.states[i];
            let mut face = self.tone(self.own(i).unwrap_or(if i == 2 { close } else { plain }));
            if state == State::Hover {
                face = mix(face, WHITE, 0.16);
            }
            let down = if state == State::Down { lip - u } else { 0 };
            let key = (if is_first { hole.0 } else { r.0 }, hole.1 + down, if is_last { hole.2 } else { r.2 - u }, hole.3 - lip + down);
            let a = self.solid(i);
            // The side of the key below its face, chequered like the app's own.
            let (side, shade) = (mix(face, BLACK, 0.47), mix(face, BLACK, 0.68));
            let chequer = |x: i32, y: i32| if (x / u + y / u) % 2 == 0 { side } else { shade };
            self.c.stepped((key.0, key.3 - u, key.2, hole.3), u, &[1], is_first, is_last, chequer, a);
            let (lit, low) = (mix(face, WHITE, 0.4), mix(face, BLACK, 0.2));
            self.c.stepped(key, u, &[1], is_first, is_last, |_, y| if y < key.1 + u { lit } else if y >= key.3 - u { low } else { face }, a);

            if self.symbols() {
                let glyph = GLYPHS[match i {
                    0 => 0,
                    1 if self.s.restore => 2,
                    1 => 1,
                    _ => 3,
                }];
                let tall = key.3 - key.1;
                let cell = ((tall as f32 * 0.6 / 7.0).round() as i32).clamp(1, ((tall - 2 * u) / 7).max(1));
                let (x, y) = (key.0 + (key.2 - key.0 - 7 * cell) / 2, key.1 + (tall - 7 * cell) / 2);
                let ink = ink_on(face);
                for (row, bits) in glyph.iter().enumerate() {
                    for col in (0..7).filter(|c| bits >> (6 - c) & 1 == 1) {
                        let (x, y) = (x + col * cell, y + row as i32 * cell);
                        self.c.fill((x, y, x + cell, y + cell), ink, a);
                    }
                }
            }
        }
    }

    fn traffic(&mut self) {
        let d = (self.height() * 0.5).round().max(6.0);
        let own = [rgb([0xf2, 0xb5, 0x3a]), rgb([0x38, 0xc4, 0x5c]), rgb([0xf9, 0x5a, 0x57])];
        let far = d + (12.0 * self.s.scale).round();
        let middle = self.s.places[1].map(|r| (r.0 + r.2) as f32 / 2.0);
        for (i, r) in (0..3).filter_map(|i| Some((i, self.s.places[i]?))).collect::<Vec<_>>() {
            // Closer together than Windows' own, but each inside the button it stands for.
            let edge = d / 2.0 + 2.0 * self.s.scale;
            let x = match (i, middle) {
                (0, Some(m)) => (m - far).clamp(r.0 as f32 + edge, r.2 as f32 - edge),
                (2, Some(m)) => (m + far).clamp(r.0 as f32 + edge, r.2 as f32 - edge),
                _ => (r.0 + r.2) as f32 / 2.0,
            };
            let y = (r.1 + r.3) as f32 / 2.0;
            // On whole or half pixels, as its width needs, so all three are alike.
            let at = |v: f32| (v - d / 2.0).round() + d / 2.0;
            let m = (at(x), at(y));
            let mut c = self.tone(self.own(i).unwrap_or(own[i]));
            match self.s.states[i] {
                State::Hover => c = mix(c, WHITE, 0.18),
                State::Down => c = mix(c, BLACK, 0.25),
                _ => {}
            }
            let a = self.solid(i);
            self.c.disc(m, d / 2.0, mix(c, BLACK, 0.18), a);
            self.c.disc(m, d / 2.0 - (0.8 * self.s.scale).max(0.8), c, a);
            if self.symbols() && self.s.states[i] != State::Disabled {
                self.symbol(i, m, d * 0.5, mix(c, BLACK, 0.62), a);
            }
        }
    }

    fn linux(&mut self, plain: bool) {
        let d = (self.height() * 0.86).round().max(8.0);
        let ink = ink_on(rgb(self.s.behind));
        for (i, r) in (0..3).filter_map(|i| Some((i, self.s.places[i]?))).collect::<Vec<_>>() {
            let at = |v: f32| (v - d / 2.0).round() + d / 2.0;
            let m = (at((r.0 + r.2) as f32 / 2.0), at((r.1 + r.3) as f32 / 2.0));
            let (state, a) = (self.s.states[i], self.solid(i));
            let awake = matches!(state, State::Hover | State::Down);
            let own = self.own(i).or((plain && i == 2 && awake).then(|| rgb([0xe0, 0x3e, 0x48]))).map(|c| self.tone(c));
            let mut symbol = ink;
            match own {
                Some(c) if !plain || awake => {
                    let c = match state {
                        State::Hover => mix(c, WHITE, 0.15),
                        State::Down => mix(c, BLACK, 0.2),
                        _ => c,
                    };
                    self.c.disc(m, d / 2.0, c, a);
                    symbol = ink_on(c);
                }
                Some(c) => symbol = c,
                None => {
                    let strong = match state {
                        State::Hover => 0.2,
                        State::Down => 0.32,
                        _ if plain => 0.0,
                        _ => 0.11,
                    };
                    self.c.disc(m, d / 2.0, ink, a * strong);
                }
            }
            if self.symbols() {
                self.symbol(i, m, d * 0.42, symbol, a);
            }
        }
    }
}

/// The buttons on nothing, as a layered window wants them: 0xAARRGGBB, with the colours already
/// multiplied by how solid they are.
pub fn draw(look: &Buttons, s: &Scene) -> Vec<u32> {
    let c = Canvas { size: s.size, px: vec![[0.0; 4]; (s.size.0.max(0) * s.size.1.max(0)) as usize] };
    let busy = s.states.iter().any(|s| matches!(s, State::Hover | State::Down));
    let mut artist = Artist { c, look, s, busy };
    match look.kind {
        Kind::Cassette => artist.cassette(),
        Kind::Traffic => artist.traffic(),
        Kind::Linux => artist.linux(false),
        Kind::LinuxPlain => artist.linux(true),
    }
    let byte = |v: f32| (v * 255.0 + 0.5) as u32;
    artist.c.px.iter().map(|p| byte(p[3]) << 24 | byte(p[0]) << 16 | byte(p[1]) << 8 | byte(p[2])).collect()
}

/// `art` on a solid colour.
pub fn on_colour(art: u32, behind: [u8; 3]) -> [u8; 3] {
    let left = 255 - (art >> 24);
    std::array::from_fn(|i| ((art >> (16 - 8 * i) & 255) + (behind[i] as u32 * left + 127) / 255).min(255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [Kind; 4] = [Kind::Cassette, Kind::Traffic, Kind::Linux, Kind::LinuxPlain];

    fn look(kind: Kind) -> Buttons {
        Buttons { kind, size: 90, on_hover: false, colours: [Paint::Windows; 3], inactive: Inactive::Same }
    }

    /// Three buttons as Windows has them at this scaling.
    fn scene(scale: f32) -> Scene {
        let p = |v: f32| (v * scale).round() as i32;
        let place = |a, b| Some((p(a), 0, p(b), p(30.0)));
        Scene { size: (p(140.0), p(30.0)), scale, places: [place(0.0, 47.0), place(47.0, 93.0), place(93.0, 140.0)], states: [State::Rest; 3], restore: false, active: true, behind: [0xf3; 3], accent: [0, 0x78, 0xd4] }
    }

    fn seen(px: &[u32], s: &Scene, r: Rect) -> usize {
        (r.1..r.3).flat_map(|y| (r.0..r.2).map(move |x| (x, y))).filter(|(x, y)| px[(y * s.size.0 + x) as usize] >> 24 > 0).count()
    }

    #[test]
    fn every_button_is_inside_its_own_place() {
        for kind in KINDS {
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
                for size in [60, 100] {
                    let mut s = scene(scale);
                    for only in 0..3 {
                        s.places = scene(scale).places;
                        let mine = s.places[only].unwrap();
                        (0..3).filter(|i| *i != only).for_each(|i| s.places[i] = None);
                        let px = draw(&Buttons { size, ..look(kind) }, &s);
                        assert!(seen(&px, &s, mine) > 0, "{kind:?} {scale} {only}");
                        assert_eq!(seen(&px, &s, (0, 0, s.size.0, s.size.1)), seen(&px, &s, mine), "{kind:?} {scale} {size} {only}");
                    }
                }
            }
        }
    }

    #[test]
    fn states_can_be_told_apart() {
        for kind in KINDS {
            for i in 0..3 {
                let of = |state| {
                    let mut s = scene(1.0);
                    s.states[i] = state;
                    draw(&look(kind), &s)
                };
                let all = [State::Rest, State::Hover, State::Down, State::Disabled].map(of);
                for a in 0..4 {
                    for b in 0..a {
                        assert_ne!(all[a], all[b], "{kind:?} button {i}: {a} and {b}");
                    }
                }
            }
            let (big, small) = (scene(1.0), Scene { restore: true, ..scene(1.0) });
            assert_ne!(draw(&look(kind), &big), draw(&look(kind), &small), "{kind:?} restore");
        }
    }

    #[test]
    fn options_do_what_they_say() {
        for kind in KINDS {
            let s = scene(1.0);
            let rest = draw(&look(kind), &s);
            let hidden = Buttons { on_hover: true, ..look(kind) };
            assert_ne!(draw(&hidden, &s), rest, "{kind:?} without symbols");
            // The pointer on one shows the symbols of all.
            let on = Scene { states: [State::Hover, State::Rest, State::Rest], ..s.clone() };
            assert_eq!(draw(&hidden, &on), draw(&look(kind), &on), "{kind:?}");
            let away = Scene { active: false, ..s.clone() };
            assert_eq!(draw(&look(kind), &away), rest, "{kind:?} the same when not in use");
            for inactive in [Inactive::Faded, Inactive::Grey] {
                let l = Buttons { inactive, ..look(kind) };
                assert_eq!(draw(&l, &s), rest);
                // Plain Linux buttons are grey already.
                assert_eq!(draw(&l, &away) == rest, inactive == Inactive::Grey && matches!(kind, Kind::Linux | Kind::LinuxPlain), "{kind:?} {inactive:?}");
            }
            assert_ne!(draw(&Buttons { colours: [Paint::Rgb([1, 200, 3]); 3], ..look(kind) }, &s), rest, "{kind:?} own colours");
            assert_ne!(draw(&Buttons { size: 60, ..look(kind) }, &s), rest);
        }
    }

    #[test]
    fn pixel_art_has_no_half_pixels() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            assert!(draw(&look(Kind::Cassette), &scene(scale)).iter().all(|p| [0, 255].contains(&(p >> 24))), "{scale}");
        }
    }

    #[test]
    fn sits_on_a_colour() {
        assert_eq!(on_colour(0, [1, 2, 3]), [1, 2, 3]);
        assert_eq!(on_colour(0xff0a_0b0c, [1, 2, 3]), [10, 11, 12]);
        assert_eq!(on_colour(0x8000_0000, [255; 3]), [127; 3]);
        let nothing = Scene { places: [None; 3], ..scene(1.0) };
        assert!(KINDS.iter().all(|k| draw(&look(*k), &nothing).iter().all(|p| *p == 0)));
    }
}