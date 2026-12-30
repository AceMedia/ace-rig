//! What is on the dock at one moment, as a plain list of things to draw. `paint` draws it and
//! tests read it, so what a strip shows can be checked without a screen.

use super::bin::{self, Part};
use super::ink::{self, Ink};
use super::layout::{self, around, slid, Laid, RectF, Span};
use super::model::Skin;
use crate::colour::{Colour, Fill};
use crate::taskbar::Edge;

/// What a piece puts on the dock. A piece is a row of these.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Its own within the piece, and the same for as long as it is there.
    pub key: String,
    pub face: Face,
    /// For screen readers and the small label.
    pub name: String,
    pub marks: Marks,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    /// A picture by its name in the picture store. As large as an icon, and it grows.
    Picture(String),
    /// Lines of text, one below the other. `paint` measures how long they are.
    Text(Vec<String>),
    /// One sign of Windows' own symbol font. It lies and grows as a picture does.
    Sign(char),
    /// The Start key. It lies and grows as a picture does.
    Start(Start),
    /// The Recycle Bin, full or empty, with the colours of the Start key in it.
    Bin(Start, bool),
    Space(u32),
    Divider,
}

/// What is behind the sign of the Start key or of the bin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Back {
    None,
    /// A tile in the four colours of Windows' flag.
    Windows,
    /// A tile in Windows' accent colour.
    Accent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    pub back: Back,
    /// How long the tile's colours take to go once round its corners, in milliseconds. 0 is still.
    pub turn_ms: u32,
    /// A light sign or a dark one. None: whichever stands out from what is behind it.
    pub light: Option<bool>,
    /// The corner radius of its piece, at 100%. 0 is a quarter of the tile.
    pub radius: u32,
}

/// How much of a tile is left free on each side of the sign on it.
const TILE_EDGE: f32 = 0.14;

/// The colours of Windows' flag, from the top left round with the clock.
pub const WINDOWS: [[u8; 3]; 4] = [[0xf2, 0x50, 0x22], [0x7f, 0xba, 0x00], [0xff, 0xb9, 0x00], [0x00, 0xa4, 0xef]];

/// How far in the colours of a shape begin, as a part of its size. It leaves the corners clear,
/// where the colours are at their purest.
pub const TURN_FROM: f32 = 0.2;

/// The colour in a corner of a tile after so many quarters of a turn: each goes on to the next
/// corner, round with the clock.
pub fn turned(corners: &[[u8; 3]; 4], corner: usize, quarters: usize) -> [u8; 3] {
    corners[(corner + 4 - quarters % 4) % 4]
}

/// The sign of the Start key in the picture store, light or dark.
pub fn start_picture(light: bool) -> &'static str {
    if light {
        "mark:start"
    } else {
        "mark:start:dark"
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marks {
    /// Open windows. Up to three dots.
    pub open: usize,
    pub active: bool,
    pub attention: bool,
    /// Paler, for something that is not available or not running now.
    pub faint: bool,
    /// A number on a corner of the icon. 0 is none.
    pub badge: u32,
    /// How far something has got, in percent.
    pub progress: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// The back of a strip, group or piece, with its border, shadow and glow.
    Plate(Box<Plate>),
    Picture(String),
    /// `shade` puts a soft patch behind it.
    Text { lines: Vec<String>, size: f32, ink: [u8; 3], shade: bool },
    Sign { sign: char, ink: [u8; 3], shade: bool },
    Dot([u8; 3]),
    /// A rounded tile with a colour in each corner, from the top left round with the clock. They
    /// go round in `turn_ms`, or stand still at 0. No radius is a quarter of its size.
    /// With a `mask`, the name of a part of the bin, the colours are only seen in that shape.
    Tile { corners: [[u8; 3]; 4], turn_ms: u32, radius: Option<f32>, mask: Option<&'static str> },
}

/// A skin with its colours looked up and its sizes in real pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    pub back: Fill,
    pub glass: bool,
    pub radius: f32,
    /// Corners that ease into the sides. Never without a radius or with a cassette.
    pub squircle: bool,
    pub border: f32,
    pub border_colour: Fill,
    pub shadow: f32,
    pub shadow_colour: Fill,
    pub glow: f32,
    pub glow_colour: Fill,
    /// The name of its picture in the picture store.
    pub picture: Option<String>,
    /// Grain, in percent.
    pub noise: u32,
    /// The size of one step of the cassette's corners. Its frame takes the place of the border.
    pub cassette: Option<u32>,
}

impl Plate {
    /// Only a colour and round corners, for the small things on top.
    pub fn plain(back: Fill, radius: f32) -> Plate {
        let none = || Fill::Plain(Colour([0; 4]));
        Plate { back, glass: false, radius, squircle: false, border: 0.0, border_colour: none(), shadow: 0.0, shadow_colour: none(), glow: 0.0, glow_colour: none(), picture: None, noise: 0, cassette: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    pub rect: RectF,
    pub opacity: f32,
    pub what: What,
}

/// Large, so the store lets go of those that are not used any more.
pub const BACK_PICTURES: &str = "back:";

pub fn back_picture(path: &str) -> String {
    format!("{BACK_PICTURES}{path}")
}

/// None when nothing of the skin is seen: then no border, shadow or glow is drawn either.
pub fn plate(skin: &Skin, scale: f32, look_up: &dyn Fn(&str) -> Option<[u8; 3]>) -> Option<Plate> {
    let size = |v: u32, p: &super::model::Paint| if p.shows() { v as f32 * scale } else { 0.0 };
    skin.seen().then(|| Plate {
        back: skin.back.now(look_up),
        glass: skin.glass,
        radius: skin.radius as f32 * scale,
        squircle: skin.squircle && skin.radius > 0 && !skin.cassette,
        border: size(skin.border, &skin.border_colour),
        border_colour: skin.border_colour.now(look_up),
        shadow: size(skin.shadow, &skin.shadow_colour),
        shadow_colour: skin.shadow_colour.now(look_up),
        glow: size(skin.glow, &skin.glow_colour),
        glow_colour: skin.glow_colour.now(look_up),
        picture: (!skin.picture.is_empty()).then(|| back_picture(&skin.picture)),
        noise: skin.noise,
        cassette: skin.cassette.then(|| (2.0 * scale).round().max(1.0) as u32),
    })
}

/// The shape of a cell for the layout. `text` measures lines at a size and gives their length
/// along the strip. All are whole pixels, so what comes after it lies on whole ones too.
pub fn item(cell: &Cell, icon: f32, scale: f32, text: &dyn Fn(&[String]) -> f32) -> layout::Item {
    match &cell.face {
        Face::Picture(_) | Face::Sign(_) | Face::Start(_) | Face::Bin(..) => layout::Item { len: icon, icon: true, spills: true },
        Face::Text(lines) => layout::Item { len: text(lines).ceil(), icon: false, spills: false },
        Face::Space(px) => layout::Item { len: (*px as f32 * scale).round(), icon: false, spills: false },
        Face::Divider => layout::Item { len: scale.round().max(1.0), icon: false, spills: false },
    }
}

/// One group with all that is on it, at one moment.
pub struct Group<'a> {
    pub id: &'a str,
    pub strip: &'a layout::Strip,
    pub laid: &'a Laid,
    /// Its cells, in the order of the items, with the background of the piece each belongs to.
    pub cells: &'a [(&'a Cell, usize)],
    pub plate: Option<&'a Plate>,
    /// The background of the whole strip, which lies under every group, and where it is along it.
    pub under: Option<(&'a Plate, Span)>,
    /// Backgrounds of the pieces.
    pub pieces: &'a [Option<Plate>],
    /// 0 is out of view, 1 in its place.
    pub far: f32,
    pub scale: f32,
    pub text_size: f32,
    /// For what is not text of a cell.
    pub ink: Ink,
    /// One for each cell, by what lies under it.
    pub inks: &'a [Ink],
    pub accent: [u8; 3],
    /// How far each cell has jumped inwards. Empty when none does.
    pub lifts: &'a [f32],
    /// The cell that is being pressed, and how far down it is, 0 to 1.
    pub press: Option<(usize, f32)>,
    /// The cell the keyboard is on.
    pub chosen: Option<usize>,
    /// Windows' animations are on, so what moves by itself may.
    pub moving: bool,
}

/// Where the background of a piece lies, along and across: round all of its cells.
pub fn around_piece(strip: &layout::Strip, scale: f32, spans: impl Iterator<Item = Span>) -> Option<(Span, Span)> {
    let inset = 3.0 * scale;
    let all = spans.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))?;
    Some(((all.0 - inset, all.1 + inset), (strip.plate().0 + inset, strip.plate().1 - inset)))
}

/// How high an icon jumps, in parts of its size. Its window has room for that, which is also
/// enough for the number on its corner.
pub const JUMP: f32 = 0.35;

/// How strong the light on the rim under a pressed item is when the item is all the way down.
/// Not bright: a key that is held is not a lamp.
const LIGHT: f32 = 0.55;
/// How far an item goes down under a press, at 100%.
const PRESS: f32 = 2.0;

/// The same in pixels, `far` of the way there. Down is down on the screen, at whichever edge the
/// strip is, as the light on the dock comes from above. `room` is what the plate has left there.
fn sunk(far: f32, scale: f32, room: f32) -> f32 {
    (PRESS * scale).round().max(1.0).min(room.max(0.0)) * far.clamp(0.0, 1.0)
}

/// How far a strip has to slide until nothing of it is seen, shadow included.
pub fn travel(strip: &layout::Strip, halo: f32) -> f32 {
    strip.depth() + halo
}

impl Group<'_> {
    pub fn nodes(&self, halo: f32, out: &mut Vec<Node>) {
        if self.far <= 0.0 || self.laid.is_empty() {
            return;
        }
        let s = self.strip;
        let place = |along: Span, across: Span| slid(s.edge, s.rect(along, across), travel(s, halo), self.far);
        let mut add = |id: String, rect: RectF, opacity: f32, what: What| out.push(Node { id: format!("{}/{id}", self.id), rect, opacity, what });
        if let Some(p) = self.plate {
            add("back".into(), place(self.laid.span, s.plate()), 1.0, What::Plate(Box::new(p.clone())));
        }
        for (n, p) in self.pieces.iter().enumerate() {
            let Some(p) = p else { continue };
            let spans = self.cells.iter().zip(&self.laid.items).filter(|((_, piece), _)| *piece == n).filter_map(|(_, s)| *s);
            let Some((along, across)) = around_piece(s, self.scale, spans) else { continue };
            add(format!("piece-{n}"), place(along, across), 1.0, What::Plate(Box::new(p.clone())));
        }
        for (n, ((cell, piece), span)) in self.cells.iter().zip(&self.laid.items).enumerate() {
            let Some(span) = *span else { continue };
            let id = format!("{piece}-{}", cell.key);
            let size = span.1 - span.0;
            let ink = self.inks.get(n).copied().unwrap_or(self.ink);
            let lift = self.lifts.get(n).copied().unwrap_or(0.0);
            let icon = s.across(s.icon.min(size), size);
            let icon = (icon.0 + lift, icon.1 + lift);
            let solid = if cell.marks.faint { 0.45 } else { 1.0 };
            let down = match self.press {
                Some((at, far)) if at == n => sunk(far, self.scale, self.below(cell, span)),
                _ => 0.0,
            };
            // Only what is the item's own goes down. The dots beside it are on the plate.
            let flat = &place;
            let place = |along: Span, across: Span| {
                let r = flat(along, across);
                (r.0, r.1 + down, r.2, r.3 + down)
            };
            // The light on the rim comes first: under the item, which may have grown over the
            // rim, and under its line and dots, which stay as they are on top of it.
            if let (Some((at, far)), false) = (self.press, matches!(cell.face, Face::Space(_) | Face::Divider)) {
                if let Some((rect, what)) = (at == n && far > 0.0).then(|| self.light(*piece, span)).flatten() {
                    add(format!("{id}/light"), flat(rect.0, rect.1), LIGHT * far.min(1.0), what);
                }
            }
            let mut across = icon;
            match &cell.face {
                Face::Picture(p) => add(id.clone(), place(span, icon), solid, What::Picture(p.clone())),
                Face::Sign(sign) => add(id.clone(), place(span, icon), solid, What::Sign { sign: *sign, ink: ink.colour, shade: ink.shade }),
                Face::Text(lines) => {
                    across = s.plate();
                    add(id.clone(), place(span, across), solid, What::Text { lines: lines.clone(), size: self.text_size, ink: ink.colour, shade: ink.shade });
                }
                Face::Bin(look, full) => {
                    let corners = match look.back {
                        Back::None => None,
                        Back::Windows => Some(WINDOWS),
                        Back::Accent => Some([self.accent; 4]),
                    };
                    let mut lay = |id: String, what: What| add(id, place(span, icon), solid, what);
                    let part = |part: Part| What::Picture(bin::name(part, *full).into());
                    if let Some(corners) = corners {
                        // The line around it is of the tone that stands out from its own colours,
                        // so there is an edge to be seen where those are lost in what is behind.
                        let light = look.light.unwrap_or_else(|| ink::light_on(&corners));
                        let turn_ms = if self.moving && look.back == Back::Windows { look.turn_ms } else { 0 };
                        lay(format!("{id}/line"), part(if light { Part::LightLine } else { Part::DarkLine }));
                        lay(format!("{id}/tile"), What::Tile { corners, turn_ms, radius: None, mask: Some(bin::name(Part::Fill, *full)) });
                        lay(id.clone(), part(Part::Relief));
                    } else {
                        // One colour, by what the group or the piece has behind it.
                        lay(id.clone(), part(if look.light.unwrap_or(ink.colour[0] > 127) { Part::Light } else { Part::Dark }));
                    }
                }
                Face::Start(start) => {
                    let corners = match start.back {
                        Back::None => None,
                        Back::Windows => Some(WINDOWS),
                        Back::Accent => Some([self.accent; 4]),
                    };
                    if let Some(corners) = corners {
                        let turn_ms = if self.moving && start.back == Back::Windows { start.turn_ms } else { 0 };
                        let radius = (start.radius > 0).then(|| start.radius as f32 * self.scale);
                        add(format!("{id}/tile"), place(span, icon), solid, What::Tile { corners, turn_ms, radius, mask: None });
                    }
                    // On a tile by its colours, and else by what the group or the piece has behind it.
                    let light = start.light.unwrap_or_else(|| corners.map_or(ink.colour[0] > 127, |c| ink::light_on(&c)));
                    // Smaller on a tile, so that the tile is seen around it and between its squares.
                    let in_by = if corners.is_some() { size * TILE_EDGE } else { 0.0 };
                    let in_by = if size == s.icon { in_by.round() } else { in_by };
                    add(id.clone(), place((span.0 + in_by, span.1 - in_by), (icon.0 + in_by, icon.1 - in_by)), solid, What::Picture(start_picture(light).into()));
                }
                Face::Space(_) => {}
                Face::Divider => {
                    let short = s.thickness * 0.25;
                    add(id.clone(), place(span, (s.plate().0 + short, s.plate().1 - short)), 0.35, What::Dot(self.ink.colour));
                }
            }
            self.dots(&id, cell.marks, span, flat, &mut add);
            if matches!(cell.face, Face::Picture(_)) {
                self.signs(&id, cell.marks, span, icon, &place, &mut add);
            }
            if self.chosen == Some(n) {
                let out = 3.0 * self.scale;
                let ring = Plate { border: (2.0 * self.scale).round().max(2.0), border_colour: Fill::Plain(Colour::rgb(self.ink.colour)), ..Plate::plain(Fill::Plain(Colour([0; 4])), 8.0 * self.scale) };
                add("chosen".into(), place((span.0 - out, span.1 + out), (across.0 - out, across.1 + out)), 1.0, What::Plate(Box::new(ring)));
            }
        }
        if let Some(span) = self.laid.more {
            add("more".into(), place(span, s.plate()), 1.0, What::Text { lines: vec!["...".into()], size: self.text_size, ink: self.ink.colour, shade: self.ink.shade });
        }
    }

    /// The light a pressed item casts on the rim of what lies under it: of its piece's background
    /// where that has one, else of the group's, and else of the whole strip's. With none of them
    /// there is no rim to light, and nothing is cast. It lies on the rim the item goes down
    /// towards: the lower one of a strip along the top or bottom of the screen, and the one at
    /// the screen edge of a strip at a side. As long as the item and in the middle of it, and
    /// never round a corner of the background: what a corner takes from one end goes from both.
    fn light(&self, piece: usize, span: Span) -> Option<((Span, Span), What)> {
        let s = self.strip;
        let own = self.pieces.get(piece).and_then(|p| p.as_ref()).and_then(|p| {
            let spans = self.cells.iter().zip(&self.laid.items).filter(|((_, of), _)| *of == piece).filter_map(|(_, s)| *s);
            around_piece(s, self.scale, spans).map(|at| (p, at))
        });
        let (p, (along, across)) = own.or_else(|| self.plate.map(|p| (p, (self.laid.span, s.plate())))).or_else(|| self.under.map(|(p, along)| (p, (along, s.plate()))))?;
        // A cassette has a frame of its own in place of the border and the round corners: one
        // step thick, and cut back three steps at each corner.
        let (rim, corner) = match p.cassette {
            Some(step) => (step as f32, 3.0 * step as f32),
            None => (p.border, p.radius.min((across.1 - across.0) / 2.0)),
        };
        let thick = rim.max((PRESS * self.scale).round()).max(1.0);
        let cut = (along.0 + corner - span.0).max(span.1 - (along.1 - corner)).max(0.0);
        let along = (span.0 + cut, span.1 - cut);
        if along.1 - along.0 < thick * 2.0 {
            return None;
        }
        let across = if s.edge == Edge::Top { (across.1 - thick, across.1) } else { (across.0, across.0 + thick) };
        let colour = Fill::Plain(Colour::rgb(self.accent));
        let glow = Plate { glow: (3.0 * self.scale).round(), glow_colour: colour.clone(), ..Plate::plain(colour, (thick / 2.0).floor().max(1.0)) };
        Some(((along, across), What::Plate(Box::new(glow))))
    }

    /// How much of the plate is below an item. Across the strip that is reckoned from its size at
    /// rest: an icon that has grown may hang out of the plate already, and goes down all the same.
    fn below(&self, cell: &Cell, span: Span) -> f32 {
        let s = self.strip;
        if matches!(s.edge, Edge::Left | Edge::Right) {
            return self.laid.span.1 - span.1;
        }
        let high = match &cell.face {
            Face::Text(lines) => lines.len() as f32 * self.text_size * 1.4,
            _ => s.icon.min(span.1 - span.0),
        };
        (s.thickness - high) / 2.0
    }

    /// The number on the corner of an icon that is further from the screen edge, and how far
    /// something has got, as a line along its other side.
    fn signs(&self, id: &str, m: Marks, span: Span, icon: Span, place: &dyn Fn(Span, Span) -> RectF, add: &mut dyn FnMut(String, RectF, f32, What)) {
        let size = icon.1 - icon.0;
        if m.badge > 0 {
            let text = if m.badge > 99 { "99+".to_string() } else { m.badge.to_string() };
            let high = (size * 0.38).max(12.0 * self.scale);
            let wide = high * [1.0, 1.35, 1.8][text.len().min(3) - 1];
            let side = matches!(self.strip.edge, Edge::Left | Edge::Right);
            let (long, deep) = if side { (high, wide) } else { (wide, high) };
            let from = if side { span.0 - long * 0.2 } else { span.1 - long * 0.8 };
            let r = place((from, from + long), (icon.1 - deep * 0.8, icon.1 + deep * 0.2));
            let back = Fill::Plain(Colour::rgb(self.accent));
            let ink = back.ink().0;
            add(format!("{id}/badge"), r, 1.0, What::Plate(Box::new(Plate::plain(back, high / 2.0))));
            add(format!("{id}/number"), r, 1.0, What::Text { lines: vec![text], size: high * 0.66, ink, shade: false });
        }
        if let Some(done) = m.progress {
            let thick = (4.0 * self.scale).round().max(2.0);
            let (from, whole) = (span.0 + size * 0.08, size * 0.84);
            let across = (icon.0 + thick * 0.5, icon.0 + thick * 1.5);
            add(format!("{id}/way"), place((from, from + whole), across), 0.8, What::Dot([0x30; 3]));
            add(format!("{id}/done"), place((from, from + whole * done.min(100) as f32 / 100.0), across), 1.0, What::Dot(self.accent));
        }
    }

    /// Open windows: a dot for each up to three, between the icon and the screen edge. The active
    /// app has a line instead.
    fn dots(&self, id: &str, m: Marks, span: Span, place: &dyn Fn(Span, Span) -> RectF, add: &mut dyn FnMut(String, RectF, f32, What)) {
        if m.open == 0 {
            return;
        }
        let dot = (4.0 * self.scale).round().max(2.0);
        let room = (self.strip.thickness - self.strip.icon) / 2.0;
        let from = self.strip.margin + ((room - dot) / 2.0).max(0.0);
        let colour = if m.active || m.attention { self.accent } else { self.ink.colour };
        let mid = (span.0 + span.1) / 2.0;
        if m.active {
            add(format!("{id}/line"), place((mid - dot * 2.0, mid + dot * 2.0), (from, from + dot)), 1.0, What::Dot(colour));
            return;
        }
        let n = m.open.min(3);
        let whole = n as f32 * dot + (n as f32 - 1.0) * dot * 0.75;
        for i in 0..n {
            let at = mid - whole / 2.0 + i as f32 * dot * 1.75;
            add(format!("{id}/dot-{i}"), place((at, at + dot), (from, from + dot)), 0.9, What::Dot(colour));
        }
    }
}

/// The part of the screen a strip's window has to cover: everything it can ever show.
pub fn window(strip: &layout::Strip, halo: f32) -> RectF {
    let whole = strip.rect((0.0, strip.length()), (0.0, strip.depth()));
    let r = around(whole, halo);
    // Not past its own screen: another one may be right beside it.
    let s = strip.screen;
    (r.0.max(s.0 as f32), r.1.max(s.1 as f32), r.2.min(s.2 as f32), r.3.min(s.3 as f32))
}

/// Where the small label or a preview of `size` goes: beside the icon, inwards, on the screen.
pub fn beside(strip: &layout::Strip, icon: RectF, size: (f32, f32), gap: f32) -> (i32, i32) {
    let s = strip.screen;
    let (mx, my) = ((icon.0 + icon.2) / 2.0, (icon.1 + icon.3) / 2.0);
    let (x, y) = match strip.edge {
        Edge::Left => (icon.2 + gap, my - size.1 / 2.0),
        Edge::Right => (icon.0 - gap - size.0, my - size.1 / 2.0),
        Edge::Top => (mx - size.0 / 2.0, icon.3 + gap),
        Edge::Bottom => (mx - size.0 / 2.0, icon.1 - gap - size.1),
    };
    let keep = |v: f32, low: i32, high: i32, len: f32| v.min(high as f32 - gap - len).max(low as f32 + gap).round() as i32;
    (keep(x, s.0, s.2, size.0), keep(y, s.1, s.3, size.1))
}

#[cfg(test)]
mod tests {
    use super::super::model::{Paint, Place};
    use super::*;
    use crate::colour::Colour;

    fn cell(key: &str, open: usize) -> Cell {
        Cell { key: key.into(), face: Face::Picture(key.into()), name: key.into(), marks: Marks { open, ..Marks::default() } }
    }

    fn strip(edge: Edge, cells: &[Cell]) -> layout::Strip {
        let items = cells.iter().map(|c| item(c, 48.0, 1.0, &|_| 60.0)).collect();
        layout::Strip {
            edge,
            screen: (0, 0, 2560, 1440),
            thickness: 68.0,
            margin: 8.0,
            ends: 8.0,
            split: 12.0,
            fill: false,
            icon: 48.0,
            grow: 1.6,
            reach: 120.0,
            mirrored: false,
            groups: vec![layout::Group { place: Place::Center, gap: 6.0, pad: 8.0, items }],
        }
    }

    fn nodes(edge: Edge, cells: &[Cell], skin: &Skin, far: f32) -> Vec<Node> {
        let s = strip(edge, cells);
        let laid = s.lay();
        let back = plate(skin, 1.0, &|_| None);
        let list: Vec<(&Cell, usize)> = cells.iter().map(|c| (c, 0)).collect();
        let mut out = Vec::new();
        Group { id: "g", strip: &s, laid: &laid.groups[0], cells: &list, plate: back.as_ref(), under: None, pieces: &[], far, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[], press: None, chosen: None, moving: true }.nodes(24.0, &mut out);
        out
    }

    fn back(text: &str) -> Skin {
        Skin { back: Paint::Own(Fill::Plain(Colour::read(text).unwrap())), border: 2, shadow: 20, glow: 10, ..Skin::none() }
    }

    #[test]
    fn a_clear_background_draws_nothing_behind_the_icons() {
        let cells = [cell("a", 0), cell("b", 0)];
        let seen = nodes(Edge::Bottom, &cells, &back("#ffffff80"), 1.0);
        assert!(matches!(&seen[0].what, What::Plate(p) if p.border == 2.0 && p.shadow == 20.0));
        let clear = nodes(Edge::Bottom, &cells, &back("#ffffff00"), 1.0);
        assert_eq!(clear.len(), 2);
        assert!(clear.iter().all(|n| matches!(n.what, What::Picture(_))));
    }

    #[test]
    fn a_squircle_needs_a_radius_and_no_cassette() {
        let of = |radius, cassette| plate(&Skin { radius, cassette, squircle: true, ..back("#ffffff") }, 1.0, &|_| None).unwrap().squircle;
        assert_eq!([of(20, false), of(0, false), of(20, true)], [true, false, false]);
        assert!(!plate(&Skin { radius: 20, ..back("#ffffff") }, 1.0, &|_| None).unwrap().squircle);
    }

    #[test]
    fn out_of_view_is_nothing_at_all_and_on_the_way_it_is_moved() {
        let cells = [cell("a", 1)];
        assert!(nodes(Edge::Right, &cells, &back("#ffffff"), 0.0).is_empty());
        let (half, whole) = (nodes(Edge::Right, &cells, &back("#ffffff"), 0.5), nodes(Edge::Right, &cells, &back("#ffffff"), 1.0));
        assert!(half.iter().zip(&whole).all(|(h, w)| h.rect.0 > w.rect.0 && h.rect.1 == w.rect.1 && h.id == w.id));
        // At the end of the way even its shadow has left the screen.
        let s = strip(Edge::Right, &cells);
        let gone = slid(Edge::Right, s.rect((0.0, 10.0), s.plate()), travel(&s, 24.0), 0.0);
        assert!(gone.0 - 24.0 >= 2560.0);
    }

    #[test]
    fn dots_say_how_many_windows() {
        let count = |open| nodes(Edge::Bottom, &[cell("a", open)], &Skin::none(), 1.0).iter().filter(|n| matches!(n.what, What::Dot(_))).count();
        assert_eq!([count(0), count(1), count(3), count(9)], [0, 1, 3, 3]);
        let mut c = cell("a", 4);
        c.marks.active = true;
        let all = nodes(Edge::Left, &[c], &Skin::none(), 1.0);
        let dots: Vec<_> = all.iter().filter(|n| matches!(n.what, What::Dot([1, 2, 3]))).collect();
        // One line, between the screen edge and the icon.
        assert_eq!(dots.len(), 1);
        assert!(dots[0].rect.0 >= 8.0 && dots[0].rect.2 <= 18.0);
    }

    #[test]
    fn a_number_and_a_line_lie_on_the_icon_inside_the_window() {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            for badge in [3, 42, 1000] {
                let mut c = cell("a", 0);
                (c.marks.badge, c.marks.progress) = (badge, Some(50));
                let all = nodes(edge, &[c], &Skin::none(), 1.0);
                let rect = |id: &str| all.iter().find(|n| n.id == id).unwrap().rect;
                let (icon, b) = (rect("g/0-a"), rect("g/0-a/badge"));
                assert!(b.0 < icon.2 && b.2 > icon.0 && b.1 < icon.3 && b.3 > icon.1, "{edge:?} {badge}");
                let w = window(&strip(edge, &[cell("a", 0)]), 48.0 * JUMP);
                assert!(b.0 >= w.0 && b.1 >= w.1 && b.2 <= w.2 && b.3 <= w.3, "{edge:?} {badge}: {b:?} in {w:?}");
                let text = all.iter().find(|n| n.id == "g/0-a/number").unwrap();
                assert!(matches!(&text.what, What::Text { lines, .. } if lines[0] == if badge > 99 { "99+".into() } else { badge.to_string() }));
                let (way, done) = (rect("g/0-a/way"), rect("g/0-a/done"));
                let area = |r: RectF| (r.2 - r.0) * (r.3 - r.1);
                assert!((area(done) / area(way) - 0.5).abs() < 0.01);
            }
        }
    }

    #[test]
    fn a_jump_goes_away_from_the_edge_and_only_moves_the_icon() {
        let (c, s) = (cell("a", 1), strip(Edge::Bottom, &[cell("a", 1)]));
        let laid = s.lay();
        let draw = |lift: f32| {
            let mut out = Vec::new();
            Group { id: "g", strip: &s, laid: &laid.groups[0], cells: &[(&c, 0)], plate: None, under: None, pieces: &[], far: 1.0, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[lift], press: None, chosen: Some(0), moving: true }.nodes(24.0, &mut out);
            out
        };
        let (rest, up) = (draw(0.0), draw(10.0));
        let find = |all: &[Node], id: &str| all.iter().find(|n| n.id == id).unwrap().rect;
        assert_eq!(find(&up, "g/0-a").1, find(&rest, "g/0-a").1 - 10.0);
        assert_eq!(find(&up, "g/0-a/dot-0"), find(&rest, "g/0-a/dot-0"));
        let (ring, icon) = (find(&rest, "g/chosen"), find(&rest, "g/0-a"));
        assert!(ring.0 < icon.0 && ring.1 < icon.1 && ring.2 > icon.2 && ring.3 > icon.3);
    }

    #[test]
    fn a_press_is_a_little_way_down_and_never_out_of_the_plate() {
        assert_eq!([sunk(1.0, 1.0, 10.0), sunk(1.0, 1.5, 10.0), sunk(1.0, 2.0, 10.0), sunk(0.5, 1.0, 10.0)], [2.0, 3.0, 4.0, 1.0]);
        assert_eq!([sunk(0.0, 1.0, 10.0), sunk(1.0, 2.0, 1.5), sunk(1.0, 1.0, 0.0), sunk(1.0, 1.0, -9.0)], [0.0, 1.5, 0.0, 0.0]);
    }

    #[test]
    fn a_pressed_item_goes_down_on_the_screen_at_every_edge_and_alone() {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let start = Face::Start(Start { back: Back::Windows, turn_ms: 0, light: None, radius: 0 });
            let mut cells = [cell("a", 1), cell("b", 1), Cell { face: start, ..cell("c", 1) }, Cell { face: Face::Text(vec!["12:00".into()]), ..cell("d", 0) }];
            cells[1].marks.badge = 3;
            let list: Vec<(&Cell, usize)> = cells.iter().map(|c| (c, 0)).collect();
            let s = strip(edge, &cells);
            let rest = s.lay().groups[0].clone();
            let grown = s.grown(&rest, &[true, true, true, false], rest.items[1].unwrap().0 + 20.0, 1.0);
            assert_ne!(rest, grown);
            let plate = plate(&back("#ffffff"), 1.0, &|_| None);
            let draw = |laid: &Laid, press| {
                let mut out = Vec::new();
                Group { id: "g", strip: &s, laid, cells: &list, plate: plate.as_ref(), under: None, pieces: &[], far: 1.0, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[], press, chosen: None, moving: true }.nodes(24.0, &mut out);
                out
            };
            for (n, own) in [(0, vec!["g/0-a"]), (1, vec!["g/0-b", "g/0-b/badge", "g/0-b/number"]), (2, vec!["g/0-c", "g/0-c/tile"]), (3, vec!["g/0-d"])] {
                // The growth under the pointer is as it was, and the press comes on top of it.
                for laid in [&rest, &grown] {
                    // The light on the rim is the one thing more, and has a test of its own.
                    let (up, down) = (draw(laid, None), draw(laid, Some((n, 1.0))).into_iter().filter(|d| !d.id.ends_with("/light")).collect::<Vec<_>>());
                    assert_eq!(up.len(), down.len());
                    for (u, d) in up.iter().zip(&down) {
                        let by = if own.contains(&u.id.as_str()) { 2.0 } else { 0.0 };
                        assert_eq!(d.rect, (u.rect.0, u.rect.1 + by, u.rect.2, u.rect.3 + by), "{edge:?} {}", u.id);
                        assert_eq!((&u.id, u.opacity, &u.what), (&d.id, d.opacity, &d.what));
                    }
                }
                let down = draw(&rest, Some((n, 1.0)));
                let (all, item) = (down[0].rect, down.iter().find(|d| d.id == own[0]).unwrap().rect);
                // The place of a text is as high as the plate, and its letters are not.
                assert!(n == 3 || item.3 <= all.3, "{edge:?} {item:?} in {all:?}");
            }
        }
    }

    #[test]
    fn a_pressed_item_lights_the_rim_it_goes_down_towards_under_its_line_and_dots() {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let mut cells = [cell("a", 2), cell("b", 1), Cell { face: Face::Space(20), ..cell("c", 0) }];
            cells[1].marks.active = true;
            let list: Vec<(&Cell, usize)> = cells.iter().map(|c| (c, 0)).collect();
            let s = strip(edge, &cells);
            let laid = s.lay().groups[0].clone();
            let draw = |skin: &Skin, press| {
                let plate = plate(skin, 1.0, &|_| None);
                let mut out = Vec::new();
                Group { id: "g", strip: &s, laid: &laid, cells: &list, plate: plate.as_ref(), under: None, pieces: &[], far: 1.0, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[], press, chosen: None, moving: true }.nodes(24.0, &mut out);
                out
            };
            let lights = |all: &[Node]| all.iter().filter(|n| n.id.ends_with("/light")).count();
            // None at rest, none with nothing behind the item, and none for what is no key.
            assert_eq!(lights(&draw(&back("#ffffff"), None)), 0);
            assert_eq!(lights(&draw(&back("#ffffff"), Some((0, 0.0)))), 0);
            assert_eq!(lights(&draw(&back("#ffffff00"), Some((0, 1.0)))), 0);
            assert_eq!(lights(&draw(&back("#ffffff"), Some((2, 1.0)))), 0);
            for (n, id, mark) in [(0, "g/0-a", "g/0-a/dot-0"), (1, "g/0-b", "g/0-b/line")] {
                let (half, down) = (draw(&back("#ffffff"), Some((n, 0.5))), draw(&back("#ffffff"), Some((n, 1.0))));
                assert_eq!(lights(&down), 1, "{edge:?}");
                let at = |all: &[Node], id: &str| all.iter().position(|d| d.id == id).unwrap();
                let (light, plate, item) = (&down[at(&down, &format!("{id}/light"))], down[0].rect, down[at(&down, id)].rect);
                // It comes on as the item goes down, and is never bright.
                assert_eq!((half[at(&half, &format!("{id}/light"))].opacity, light.opacity), (LIGHT / 2.0, LIGHT));
                assert!(LIGHT < 0.7);
                assert!(matches!(&light.what, What::Plate(p) if p.back == Fill::Plain(Colour::rgb([1, 2, 3])) && p.glow > 0.0));
                // Above the background in the drawing, and below the icon and its line or dots.
                assert!(at(&down, &format!("{id}/light")) < at(&down, id) && at(&down, id) < at(&down, mark), "{edge:?}");
                // The border is 2: so is the light, on the rim and as long as the item.
                let r = light.rect;
                let on = match edge {
                    Edge::Bottom | Edge::Top => r.3 == plate.3 && r.1 == plate.3 - 2.0 && (r.0, r.2) == (item.0, item.2),
                    Edge::Left => r.0 == plate.0 && r.2 == plate.0 + 2.0 && (r.1, r.3) == (item.1 - 2.0, item.3 - 2.0),
                    Edge::Right => r.2 == plate.2 && r.0 == plate.2 - 2.0 && (r.1, r.3) == (item.1 - 2.0, item.3 - 2.0),
                };
                assert!(on, "{edge:?} {r:?} on {plate:?} by {item:?}");
            }
            // Round corners: the light of the first item stops where the corner begins.
            let round = draw(&Skin { radius: 20, ..back("#ffffff") }, Some((0, 1.0)));
            let (light, plate, item) = (round.iter().find(|d| d.id == "g/0-a/light").unwrap().rect, round[0].rect, round.iter().find(|d| d.id == "g/0-a").unwrap().rect);
            let (from, to, item) = if matches!(edge, Edge::Left | Edge::Right) { (light.1 - plate.1, light.3 - plate.1, (item.1 - 2.0, item.3 - 2.0)) } else { (light.0 - plate.0, light.2 - plate.0, (item.0, item.2)) };
            assert_eq!(from, 20.0, "{edge:?}");
            // And it stays in the middle of the item.
            assert_eq!(from + to, item.0 + item.1 - 2.0 * if matches!(edge, Edge::Left | Edge::Right) { plate.1 } else { plate.0 }, "{edge:?}");
            // A cassette: one step thick, and three steps clear of each corner.
            let boxed = draw(&Skin { cassette: true, radius: 40, border: 12, ..back("#ffffff") }, Some((0, 1.0)));
            let l = boxed.iter().find(|d| d.id == "g/0-a/light").unwrap().rect;
            assert_eq!((l.2 - l.0).min(l.3 - l.1), 2.0, "{edge:?}");
        }
    }

    #[test]
    fn the_light_is_on_the_background_of_the_items_own_piece_where_it_has_one() {
        let cells = [cell("a", 0), cell("b", 0)];
        let s = strip(Edge::Bottom, &cells);
        let laid = s.lay().groups[0].clone();
        let own = plate(&back("#202020"), 1.0, &|_| None);
        let pieces = [None, own];
        let mut out = Vec::new();
        Group { id: "g", strip: &s, laid: &laid, cells: &[(&cells[0], 0), (&cells[1], 1)], plate: None, under: None, pieces: &pieces, far: 1.0, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[], press: Some((1, 1.0)), chosen: None, moving: true }.nodes(24.0, &mut out);
        let rect = |id: &str| out.iter().find(|n| n.id == id).unwrap().rect;
        let (light, piece) = (rect("g/1-b/light"), rect("g/piece-1"));
        assert_eq!((light.3, light.3 - light.1), (piece.3, 2.0));
        // And an item with nothing of its own behind it, on a group with nothing either, has none.
        let mut bare = Vec::new();
        Group { id: "g", strip: &s, laid: &laid, cells: &[(&cells[0], 0), (&cells[1], 1)], plate: None, under: None, pieces: &pieces, far: 1.0, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[], press: Some((0, 1.0)), chosen: None, moving: true }.nodes(24.0, &mut bare);
        assert!(bare.iter().all(|n| !n.id.ends_with("/light")));
        // Unless the whole strip has a background: then that is what is lit.
        let whole = plate(&back("#303030"), 1.0, &|_| None);
        let mut on = Vec::new();
        Group { id: "g", strip: &s, laid: &laid, cells: &[(&cells[0], 0), (&cells[1], 1)], plate: None, under: whole.as_ref().map(|p| (p, (0.0, 2560.0))), pieces: &pieces, far: 1.0, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[], press: Some((0, 1.0)), chosen: None, moving: true }.nodes(24.0, &mut on);
        let (l, icon) = (on.iter().find(|n| n.id == "g/0-a/light").unwrap().rect, on.iter().find(|n| n.id == "g/0-a").unwrap().rect);
        assert_eq!((l.0, l.2, l.3), (icon.0, icon.2, s.rect((0.0, 1.0), s.plate()).3));
    }
    /// The Start key alone, as it is drawn over `ink` with Windows' animations on or off.
    fn start(st: Start, ink: Ink, moving: bool) -> Vec<Node> {
        alone(Face::Start(st), ink, moving)
    }

    fn alone(face: Face, ink: Ink, moving: bool) -> Vec<Node> {
        let c = Cell { face, ..cell("start", 0) };
        let s = strip(Edge::Right, std::slice::from_ref(&c));
        let laid = s.lay();
        let mut out = Vec::new();
        Group { id: "g", strip: &s, laid: &laid.groups[0], cells: &[(&c, 0)], plate: None, under: None, pieces: &[], far: 1.0, scale: 1.5, text_size: 12.0, ink, inks: &[], accent: [0, 0x40, 0x80], lifts: &[], press: None, chosen: None, moving }.nodes(24.0, &mut out);
        out
    }

    #[test]
    fn the_start_key_has_a_tile_behind_its_sign_when_asked() {
        use super::super::ink::PLAIN;
        let plain = Start { back: Back::None, turn_ms: 16_000, light: None, radius: 0 };
        let dark_ink = Ink { colour: [0; 3], shade: false };
        let sign = |all: &[Node]| match &all.last().unwrap().what {
            What::Picture(p) => p.clone(),
            other => panic!("{other:?}"),
        };
        // Without one it is the sign alone, in the tone of the text there.
        let bare = start(plain, PLAIN, true);
        assert_eq!((bare.len(), sign(&bare).as_str()), (1, "mark:start"));
        assert_eq!(sign(&start(plain, dark_ink, true)), "mark:start:dark");
        assert_eq!(sign(&start(Start { light: Some(true), ..plain }, dark_ink, true)), "mark:start");
        // Windows' colours go round, under a dark sign, in the very place of the sign.
        let flag = start(Start { back: Back::Windows, ..plain }, PLAIN, true);
        assert_eq!((flag.len(), flag[0].id.as_str(), flag[1].id.as_str()), (2, "g/0-start/tile", "g/0-start"));
        assert_eq!(flag[0].what, What::Tile { corners: WINDOWS, turn_ms: 16_000, radius: None, mask: None });
        assert_eq!(sign(&flag), "mark:start:dark");
        // The sign is smaller than its tile, in the middle of it.
        let (tile, mark) = (flag[0].rect, flag[1].rect);
        assert!(mark.0 > tile.0 + 5.0 && mark.1 > tile.1 + 5.0 && (tile.0 + tile.2 - mark.0 - mark.2).abs() < 0.01 && (tile.1 + tile.3 - mark.1 - mark.3).abs() < 0.01);
        assert_eq!(bare[0].rect, tile, "and without a tile as large as the tile would be");
        assert_eq!(sign(&start(Start { back: Back::Windows, light: Some(true), ..plain }, PLAIN, true)), "mark:start");
        // Still when asked, and when Windows' animations are off.
        for (st, moving) in [(Start { back: Back::Windows, turn_ms: 0, ..plain }, true), (Start { back: Back::Windows, ..plain }, false)] {
            assert!(matches!(start(st, PLAIN, moving)[0].what, What::Tile { turn_ms: 0, .. }));
        }
        // The accent colour is one colour, which has nothing to turn. Its piece's corners count.
        let accent = start(Start { back: Back::Accent, radius: 8, ..plain }, PLAIN, true);
        assert_eq!(accent[0].what, What::Tile { corners: [[0, 0x40, 0x80]; 4], turn_ms: 0, radius: Some(12.0), mask: None });
        assert_eq!(sign(&accent), "mark:start");
    }

    #[test]
    fn the_bin_is_of_the_start_keys_family_and_shows_whether_it_is_full() {
        use super::super::ink::PLAIN;
        let look = Start { back: Back::Windows, turn_ms: 16_000, light: None, radius: 0 };
        let dark_ink = Ink { colour: [0; 3], shade: false };
        let names = |all: &[Node]| all.iter().map(|n| match &n.what { What::Picture(p) => p.clone(), What::Tile { mask, .. } => mask.unwrap_or("none").to_string(), other => panic!("{other:?}") }).collect::<Vec<_>>();
        for full in [false, true] {
            let part = |p: Part| bin::name(p, full).to_string();
            for (moving, turn_ms) in [(true, 16_000), (false, 0)] {
                // The Start key's colours, moving as they do there, but in the shape of the bin.
                let all = alone(Face::Bin(look, full), PLAIN, moving);
                assert_eq!(names(&all), [part(Part::DarkLine), part(Part::Fill), part(Part::Relief)]);
                assert_eq!(all[1].what, What::Tile { corners: WINDOWS, turn_ms, radius: None, mask: Some(bin::name(Part::Fill, full)) });
                // As large as Start's tile, all parts alike, each with an id of its own.
                let key = start(look, PLAIN, moving);
                assert!(all.iter().all(|n| n.rect == key[0].rect));
                assert_eq!(all.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["g/0-start/line", "g/0-start/tile", "g/0-start"]);
            }
            // A dark accent colour gets a light line, and the user has the last word.
            let accent = Start { back: Back::Accent, radius: 8, ..look };
            assert_eq!(names(&alone(Face::Bin(accent, full), PLAIN, true))[0], part(Part::LightLine));
            assert_eq!(names(&alone(Face::Bin(Start { light: Some(false), ..accent }, full), PLAIN, true))[0], part(Part::DarkLine));
            // Alone it is of one tone, by what is behind it.
            let bare = Start { back: Back::None, ..look };
            assert_eq!(names(&alone(Face::Bin(bare, full), PLAIN, true)), [part(Part::Light)]);
            assert_eq!(names(&alone(Face::Bin(bare, full), dark_ink, true)), [part(Part::Dark)]);
        }
        // It lies and grows as an icon does.
        let bin = Cell { face: Face::Bin(look, true), ..cell("bin", 0) };
        assert_eq!(item(&bin, 48.0, 1.0, &|_| 0.0), item(&cell("a", 0), 48.0, 1.0, &|_| 0.0));
    }

    #[test]
    fn the_colours_of_a_tile_go_round_its_corners() {
        for quarters in 0..9 {
            let now: Vec<[u8; 3]> = (0..4).map(|corner| turned(&WINDOWS, corner, quarters)).collect();
            // All four are there at every quarter, each one corner further than before.
            assert!(WINDOWS.iter().all(|c| now.contains(c)));
            assert_eq!(now[(quarters + 1) % 4], WINDOWS[1]);
        }
        assert_eq!(turned(&WINDOWS, 2, 4), WINDOWS[2]);
    }

    #[test]
    fn an_icon_grows_away_from_the_edge_and_stays_where_it_is_across() {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let cells: Vec<Cell> = (0..6).map(|n| cell(&format!("app{n}"), 0)).collect();
            let s = strip(edge, &cells);
            let rest = s.lay().groups[0].clone();
            let list: Vec<(&Cell, usize)> = cells.iter().map(|c| (c, 0)).collect();
            let draw = |laid: &Laid| {
                let mut out = Vec::new();
                Group { id: "g", strip: &s, laid, cells: &list, plate: None, under: None, pieces: &[], far: 1.0, scale: 1.0, text_size: 12.0, ink: super::super::ink::PLAIN, inks: &[], accent: [1, 2, 3], lifts: &[], press: None, chosen: None, moving: true }.nodes(24.0, &mut out);
                out
            };
            // The side towards the screen edge, and how far the icon goes from there.
            let near = |r: RectF| match edge {
                Edge::Left => (r.0, r.2 - r.0),
                Edge::Right => (-r.2, r.2 - r.0),
                Edge::Top => (r.1, r.3 - r.1),
                Edge::Bottom => (-r.3, r.3 - r.1),
            };
            let still = draw(&rest);
            let mut deepest: f32 = 0.0;
            for at in [rest.items[0].unwrap().0, rest.items[2].unwrap().0 + 20.0, rest.items[5].unwrap().1 - 1.0] {
                for (a, b) in still.iter().zip(draw(&s.grown(&rest, &[true; 6], at, 1.0))) {
                    assert_eq!(near(a.rect).0, near(b.rect).0, "{edge:?}");
                    assert!(near(b.rect).1 >= near(a.rect).1 - 0.01);
                    deepest = deepest.max(near(b.rect).1);
                }
            }
            assert!(deepest > 70.0);
        }
    }

    #[test]
    fn every_id_is_used_once() {
        let mut cells: Vec<Cell> = (0..5).map(|n| cell(&format!("app{n}"), 3)).collect();
        (cells[1].marks.badge, cells[1].marks.progress) = (7, Some(10));
        cells.push(Cell { face: Face::Divider, ..cell("line", 0) });
        cells.push(Cell { face: Face::Text(vec!["12:00".into()]), ..cell("clock", 0) });
        let all = nodes(Edge::Top, &cells, &back("#000000"), 1.0);
        let mut ids: Vec<_> = all.iter().map(|n| &n.id).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn a_label_stays_on_the_screen() {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let s = strip(edge, &[]);
            for along in [0.0, 700.0, s.length() - 48.0] {
                let (x, y) = beside(&s, s.rect((along, along + 48.0), (18.0, 66.0)), (300.0, 200.0), 8.0);
                assert!(x >= 8 && y >= 8 && x + 300 <= 2552 && y + 200 <= 1432, "{edge:?} {along}: {x} {y}");
            }
            let w = window(&s, 30.0);
            assert!(w.0 >= 0.0 && w.1 >= 0.0 && w.2 <= 2560.0 && w.3 <= 1440.0);
        }
    }
}
