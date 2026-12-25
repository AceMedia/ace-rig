//! What is on the dock at one moment, as a plain list of things to draw. `paint` draws it and
//! tests read it, so what a strip shows can be checked without a screen.

use super::layout::{self, around, slid, Laid, RectF, Span};
use super::model::Skin;
use crate::colour::Fill;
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
    Space(u32),
    Divider,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marks {
    /// Open windows. Up to three dots.
    pub open: usize,
    pub active: bool,
    pub attention: bool,
    /// How solid the picture is: 1.0, or less for something that is not available now.
    pub faint: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// The back of a strip, group or piece, with its border, shadow and glow.
    Plate(Box<Plate>),
    Picture(String),
    Text { lines: Vec<String>, size: f32, ink: [u8; 3] },
    Dot([u8; 3]),
}

/// A skin with its colours looked up and its sizes in real pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    pub back: Fill,
    pub glass: bool,
    pub radius: f32,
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
/// along the strip.
pub fn item(cell: &Cell, icon: f32, scale: f32, text: &dyn Fn(&[String]) -> f32) -> layout::Item {
    match &cell.face {
        Face::Picture(_) => layout::Item { len: icon, icon: true, spills: true },
        Face::Text(lines) => layout::Item { len: text(lines), icon: false, spills: false },
        Face::Space(px) => layout::Item { len: *px as f32 * scale, icon: false, spills: false },
        Face::Divider => layout::Item { len: (1.0 * scale).max(1.0), icon: false, spills: false },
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
    /// Backgrounds of the pieces.
    pub pieces: &'a [Option<Plate>],
    /// 0 is out of view, 1 in its place.
    pub far: f32,
    pub scale: f32,
    pub text_size: f32,
    pub ink: [u8; 3],
    pub accent: [u8; 3],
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
        let inset = 3.0 * self.scale;
        for (n, p) in self.pieces.iter().enumerate() {
            let Some(p) = p else { continue };
            let spans = self.cells.iter().zip(&self.laid.items).filter(|((_, piece), _)| *piece == n).filter_map(|(_, s)| *s);
            let Some(all) = spans.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else { continue };
            let across = (s.plate().0 + inset, s.plate().1 - inset);
            add(format!("piece-{n}"), place((all.0 - inset, all.1 + inset), across), 1.0, What::Plate(Box::new(p.clone())));
        }
        for ((cell, piece), span) in self.cells.iter().zip(&self.laid.items) {
            let Some(span) = *span else { continue };
            let id = format!("{piece}-{}", cell.key);
            let size = span.1 - span.0;
            match &cell.face {
                Face::Picture(p) => {
                    let opacity = if cell.marks.faint { 0.45 } else { 1.0 };
                    add(id.clone(), place(span, s.across(s.icon.min(size), size)), opacity, What::Picture(p.clone()));
                }
                Face::Text(lines) => add(id.clone(), place(span, s.plate()), 1.0, What::Text { lines: lines.clone(), size: self.text_size, ink: self.ink }),
                Face::Space(_) => {}
                Face::Divider => {
                    let short = s.thickness * 0.25;
                    add(id.clone(), place(span, (s.plate().0 + short, s.plate().1 - short)), 0.35, What::Dot(self.ink));
                }
            }
            self.dots(&id, cell.marks, span, &place, &mut add);
        }
        if let Some(span) = self.laid.more {
            add("more".into(), place(span, s.plate()), 1.0, What::Text { lines: vec!["...".into()], size: self.text_size, ink: self.ink });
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
        let colour = if m.active || m.attention { self.accent } else { self.ink };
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
        Group { id: "g", strip: &s, laid: &laid.groups[0], cells: &list, plate: back.as_ref(), pieces: &[], far, scale: 1.0, text_size: 12.0, ink: [255; 3], accent: [1, 2, 3] }.nodes(24.0, &mut out);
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
    fn every_id_is_used_once() {
        let mut cells: Vec<Cell> = (0..5).map(|n| cell(&format!("app{n}"), 3)).collect();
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
