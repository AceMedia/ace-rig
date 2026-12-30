//! Where everything on a strip goes. Only numbers in and numbers out, so it is the same code for
//! every edge, screen, scaling and reading direction, and all of it is tested.
//!
//! Lengths run *along* the edge (left to right, or top to bottom) and *across* it (from the
//! screen edge inwards). Only `Strip::rect` knows which way that is on the screen. Real pixels.

use super::model::Place;
use crate::taskbar::{Edge, Rect};

/// Left, top, right, bottom, in parts of a pixel so that growth is smooth.
pub type RectF = (f32, f32, f32, f32);
/// From and to, along the edge.
pub type Span = (f32, f32);

/// The smallest an icon is made before some have to go into the overflow.
const SMALLEST: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub len: f32,
    /// It grows under the pointer and gets smaller when room is short.
    pub icon: bool,
    /// It may go into the overflow when there is still too little room.
    pub spills: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub place: Place,
    pub gap: f32,
    pub pad: f32,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    pub edge: Edge,
    pub screen: Rect,
    pub thickness: f32,
    pub margin: f32,
    pub ends: f32,
    pub split: f32,
    pub fill: bool,
    /// The side of an icon.
    pub icon: f32,
    /// 1.0 is no growth.
    pub grow: f32,
    /// How far from the pointer icons still grow.
    pub reach: f32,
    /// Right to left: what starts at the left starts at the right. Only along the top and bottom.
    pub mirrored: bool,
    pub groups: Vec<Group>,
}

/// One group in its place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    /// With its padding. Empty when there is nothing in it.
    pub span: Span,
    /// One for each item. None went into the overflow.
    pub items: Vec<Option<Span>>,
    /// The button that opens the overflow.
    pub more: Option<Span>,
}

impl Laid {
    pub fn is_empty(&self) -> bool {
        self.span.1 <= self.span.0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub groups: Vec<Laid>,
    /// How much smaller icons are than asked for. 1.0 when there is room.
    pub squeeze: f32,
    /// The background of the whole strip.
    pub back: Option<Span>,
}

fn is_side(edge: Edge) -> bool {
    matches!(edge, Edge::Left | Edge::Right)
}

impl Strip {
    /// How long its screen edge is.
    pub fn length(&self) -> f32 {
        let s = self.screen;
        (if is_side(self.edge) { s.3 - s.1 } else { s.2 - s.0 }) as f32
    }

    /// The place on the screen of a part of the strip.
    pub fn rect(&self, along: Span, across: Span) -> RectF {
        let s = self.screen;
        let (l, t, r, b) = (s.0 as f32, s.1 as f32, s.2 as f32, s.3 as f32);
        let (from, to) = if self.mirrored && !is_side(self.edge) { (self.length() - along.1, self.length() - along.0) } else { along };
        match self.edge {
            Edge::Left => (l + across.0, t + from, l + across.1, t + to),
            Edge::Right => (r - across.1, t + from, r - across.0, t + to),
            Edge::Top => (l + from, t + across.0, l + to, t + across.1),
            Edge::Bottom => (l + from, b - across.1, l + to, b - across.0),
        }
    }

    /// The other way round: where a point of the screen is along and across the strip.
    pub fn point(&self, at: (i32, i32)) -> (f32, f32) {
        let s = self.screen;
        // The middle of the pixel, so that a point on the last one is still inside.
        let (x, y) = (at.0 as f32 + 0.5, at.1 as f32 + 0.5);
        let along = if is_side(self.edge) { y - s.1 as f32 } else { x - s.0 as f32 };
        let across = match self.edge {
            Edge::Left => x - s.0 as f32,
            Edge::Right => s.2 as f32 - x,
            Edge::Top => y - s.1 as f32,
            Edge::Bottom => s.3 as f32 - y,
        };
        (if self.mirrored && !is_side(self.edge) { self.length() - along } else { along }, across)
    }

    /// Across: the background.
    pub fn plate(&self) -> Span {
        (self.margin, self.margin + self.thickness)
    }

    /// Across: something `size` thick in the middle of the background, which grows inwards.
    pub fn across(&self, size: f32, grown: f32) -> Span {
        // On a whole pixel, or a picture there is spread over two.
        let from = (self.margin + (self.thickness - size) / 2.0).round();
        (from, from + grown)
    }

    /// How far in the part that takes the pointer comes: the background, or the icon under the
    /// pointer where that has grown past it. Never further than an icon can grow.
    pub fn reach(&self, grown: Option<f32>) -> f32 {
        let icon = grown.map_or(0.0, |g| self.across(self.icon, g.min(self.icon * self.grow)).1);
        self.plate().1.max(icon)
    }

    /// The furthest anything reaches inwards while it grows.
    pub fn depth(&self) -> f32 {
        self.plate().1.max(self.across(self.icon, self.icon * self.grow).1)
    }

    fn needs(&self, squeeze: f32, left_out: &[usize]) -> f32 {
        let mut total = 0.0;
        let mut groups = 0;
        for (g, out) in self.groups.iter().zip(left_out) {
            if g.items.is_empty() {
                continue;
            }
            groups += 1;
            total += self.group_needs(g, squeeze, *out);
        }
        total + self.split * (groups as f32 - 1.0).max(0.0)
    }

    fn group_needs(&self, g: &Group, squeeze: f32, out: usize) -> f32 {
        let kept = kept(&g.items, out);
        let more = if out > 0 { 1 } else { 0 };
        let lengths: f32 = g.items.iter().zip(&kept).filter(|(_, k)| **k).map(|(i, _)| length(i, squeeze)).sum();
        let count = kept.iter().filter(|k| **k).count() + more;
        g.pad * 2.0 + lengths + more as f32 * self.icon * squeeze + g.gap * (count as f32 - 1.0).max(0.0)
    }

    /// Puts every group and item in its place at rest.
    pub fn lay(&self) -> Layout {
        let room = (self.length() - self.ends * 2.0).max(0.0);
        let mut out = vec![0usize; self.groups.len()];
        let mut squeeze = 1.0;
        let full = self.needs(1.0, &out);
        if full > room {
            let icons: f32 = self.groups.iter().flat_map(|g| &g.items).filter(|i| i.icon).map(|i| i.len).sum();
            squeeze = if icons > 0.0 { (1.0 - (full - room) / icons).clamp(SMALLEST, 1.0) } else { 1.0 };
            // Then one at a time from the group with the most that can go.
            while self.needs(squeeze, &out) > room + 0.01 {
                let left = |i: usize| self.groups[i].items.iter().filter(|x| x.spills).count() - out[i];
                let Some(most) = (0..self.groups.len()).filter(|i| left(*i) > 0).max_by_key(|i| left(*i)) else { break };
                out[most] += 1;
            }
        }

        let lens: Vec<f32> = self.groups.iter().zip(&out).map(|(g, o)| if g.items.is_empty() { 0.0 } else { self.group_needs(g, squeeze, *o) }).collect();
        let run = |place: Place| -> f32 {
            let all: Vec<f32> = self.groups.iter().zip(&lens).filter(|(g, l)| g.place == place && **l > 0.0).map(|(_, l)| *l).collect();
            all.iter().sum::<f32>() + self.split * (all.len() as f32 - 1.0).max(0.0)
        };
        let apart = |len: f32| if len > 0.0 { len + self.split } else { 0.0 };
        let (from, to) = (self.ends, self.length() - self.ends);
        let (start, middle, end) = (run(Place::Start), run(Place::Center), run(Place::End));
        // In the middle of the edge, unless what is at the ends needs that room.
        let lowest = from + apart(start);
        let highest = (to - apart(end) - middle).max(lowest);
        let centred = ((self.length() - middle) / 2.0).clamp(lowest, highest).round();
        let mut next = [from, centred, (to - end).max(from)];

        let mut groups = Vec::with_capacity(self.groups.len());
        for ((g, len), out) in self.groups.iter().zip(&lens).zip(&out) {
            if *len <= 0.0 {
                groups.push(Laid { items: vec![None; g.items.len()], ..Laid::default() });
                continue;
            }
            let at = &mut next[g.place as usize];
            let span = (*at, *at + len);
            *at = span.1 + self.split;
            let mut x = span.0 + g.pad;
            let mut take = |len: f32| {
                let s = (x, x + len);
                x = s.1 + g.gap;
                s
            };
            let items = g.items.iter().zip(kept(&g.items, *out)).map(|(i, k)| k.then(|| take(length(i, squeeze)))).collect();
            let more = (*out > 0).then(|| take(self.icon * squeeze));
            groups.push(Laid { span, items, more });
        }
        let back = if self.fill {
            Some((self.ends, self.length() - self.ends))
        } else {
            groups.iter().filter(|g| !g.is_empty()).map(|g| g.span).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
        };
        Layout { groups, squeeze, back }
    }

    /// The part of the screen edge that brings out each group: its own part and a little more.
    /// Two neighbours share what is between them, and the last one has the corner.
    pub fn zones(&self, laid: &Layout, slack: f32) -> Vec<Option<Span>> {
        let mut order: Vec<usize> = (0..laid.groups.len()).filter(|i| !laid.groups[*i].is_empty()).collect();
        order.sort_by(|a, b| laid.groups[*a].span.0.total_cmp(&laid.groups[*b].span.0));
        let mut zones = vec![None; laid.groups.len()];
        for (n, i) in order.iter().enumerate() {
            let span = laid.groups[*i].span;
            let before = n.checked_sub(1).map(|p| laid.groups[order[p]].span.1);
            let after = order.get(n + 1).map(|p| laid.groups[*p].span.0);
            let from = match before {
                Some(b) => ((b + span.0) / 2.0).max(span.0 - slack),
                None if span.0 - self.ends <= slack => 0.0,
                None => span.0 - slack,
            };
            let to = match after {
                Some(a) => ((span.1 + a) / 2.0).min(span.1 + slack),
                None if self.length() - self.ends - span.1 <= slack => self.length(),
                None => span.1 + slack,
            };
            zones[*i] = Some((from, to));
        }
        zones
    }

    /// Where the pointer is along the edge, if it is on the resting place of a group or on what
    /// may grow out of it. Growth is measured from here and never from what is drawn, so it
    /// cannot move the thing it is measured from.
    pub fn over(&self, rest: &Laid, at: (i32, i32)) -> Option<f32> {
        let (along, across) = self.point(at);
        (!rest.is_empty() && across >= 0.0 && across < self.depth() && along >= rest.span.0 && along < rest.span.1).then_some(along)
    }

    /// How much longer each item wants to be with the pointer at `at` along the edge, the
    /// overflow button last. Growth is a density around the pointer, and an icon grows by the
    /// sum of it over its own resting place.
    pub fn swell(&self, g: &Laid, icons: &[bool], at: f32) -> Vec<f32> {
        let more = self.grow - 1.0;
        let on = more > 0.0 && self.reach > 0.0 && !g.is_empty();
        let sum = |x: f32| {
            let t = (x - at).clamp(-self.reach, self.reach);
            more / 2.0 * (t + self.reach / std::f32::consts::PI * (std::f32::consts::PI * t / self.reach).sin())
        };
        let icons = icons.iter().copied().chain(std::iter::repeat(false));
        g.items.iter().zip(icons).map(|(s, i)| (*s, i)).chain([(g.more, true)]).map(|(s, icon)| s.filter(|_| on && icon).map_or(0.0, |s| sum(s.1) - sum(s.0))).collect()
    }

    /// The group with each item longer by its part of `more`, as `swell` counts them. Icons
    /// never overlap and the gaps stay as they are.
    ///
    /// The row is put so that what is under the pointer stays about under it. That is reckoned
    /// over one icon and one gap around the pointer and not at the very point: gaps do not grow,
    /// so held at the point itself the whole row went to and fro each time the pointer crossed
    /// one. `slip` moves it along, for a pointer that comes back somewhere else.
    pub fn swollen(&self, g: &Laid, more: &[f32], at: f32, slip: f32) -> Laid {
        if g.is_empty() || (slip == 0.0 && more.iter().all(|m| *m == 0.0)) {
            return g.clone();
        }
        let mut moved = slip - self.before(g, more, at);
        let mut span = (g.span.0 + moved, 0.0);
        let mut spans: Vec<Option<Span>> = Vec::with_capacity(g.items.len() + 1);
        for (s, m) in row(g, more) {
            spans.push(s.map(|s| {
                let from = s.0 + moved;
                moved += m;
                (from, s.1 + moved)
            }));
        }
        span.1 = g.span.1 + moved;
        // Near the end of the edge there is no room to grow that way, so the row moves over.
        let (low, high) = (self.ends.min(g.span.0), (self.length() - self.ends).max(g.span.1));
        let over = if span.0 < low {
            low - span.0
        } else if span.1 > high {
            (high - span.1).max(low - span.0)
        } else {
            0.0
        };
        let shift = |s: Span| (s.0 + over, s.1 + over);
        span = shift(span);
        let more = spans.pop().flatten().map(shift);
        Laid { span, items: spans.into_iter().map(|s| s.map(shift)).collect(), more }
    }

    /// How much of the growth lies before the pointer, evened out over one icon and one gap.
    fn before(&self, g: &Laid, more: &[f32], at: f32) -> f32 {
        let there: Vec<(Span, f32)> = row(g, more).filter_map(|(s, m)| s.map(|s| (s, m))).collect();
        let gap = there.windows(2).map(|w| w[1].0 .0 - w[0].0 .1).next().unwrap_or(0.0);
        let pitch = there.iter().find(|r| r.1 != 0.0).map_or(self.icon, |r| r.0 .1 - r.0 .0) + gap.max(0.0);
        // The part of an item before a point, summed over all points up to `x`.
        let summed = |s: Span, x: f32| {
            let len = (s.1 - s.0).max(f32::EPSILON);
            let t = (x - s.0).clamp(0.0, len);
            t * t / (2.0 * len) + (x - s.1).max(0.0)
        };
        there.iter().map(|(s, m)| m * (summed(*s, at + pitch / 2.0) - summed(*s, at - pitch / 2.0)) / pitch).sum()
    }

    /// The `slip` that leaves a row where it is shown when the pointer comes back at `at`.
    pub fn slipped(&self, rest: &Laid, shown: &Laid, more: &[f32], at: f32) -> f32 {
        shown.span.0 - (rest.span.0 - self.before(rest, more, at))
    }

    /// The group as it is once every icon has grown, with the pointer at `at` along the edge.
    #[cfg(test)]
    pub fn grown(&self, g: &Laid, icons: &[bool], at: f32, strength: f32) -> Laid {
        let more: Vec<f32> = self.swell(g, icons, at).iter().map(|m| m * strength.clamp(0.0, 1.0)).collect();
        self.swollen(g, &more, at, 0.0)
    }

    /// What is at a point of the screen. The gap to the screen edge counts, so that pushing the
    /// pointer against the edge still hits the icon there.
    pub fn hit(&self, g: &Laid, at: (i32, i32)) -> Option<Hit> {
        let (along, across) = self.point(at);
        if g.is_empty() || across < 0.0 || along < g.span.0 || along >= g.span.1 {
            return None;
        }
        let on = |s: Span| along >= s.0 && along < s.1;
        let deep = |s: Span| self.plate().1.max(self.across(self.icon, s.1 - s.0).1);
        let found = g.items.iter().position(|s| s.is_some_and(on));
        if let Some(i) = found.filter(|i| across < g.items[*i].map_or(0.0, deep)) {
            return Some(Hit::Item(i));
        }
        if across >= self.plate().1 {
            return None;
        }
        Some(if g.more.is_some_and(on) { Hit::More } else { Hit::Between })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Item(usize),
    More,
    /// On the group, but on nothing in it.
    Between,
}

fn length(i: &Item, squeeze: f32) -> f32 {
    if i.icon {
        i.len * squeeze
    } else {
        i.len
    }
}

/// Every item of a group with its part of `more`, the overflow button last.
fn row<'a>(g: &'a Laid, more: &'a [f32]) -> impl Iterator<Item = (Option<Span>, f32)> + 'a {
    g.items.iter().copied().chain([g.more]).zip(more.iter().copied().chain(std::iter::repeat(0.0)))
}

/// Which items stay when `out` of them have to go: the last ones that can.
fn kept(items: &[Item], out: usize) -> Vec<bool> {
    let mut kept = vec![true; items.len()];
    items.iter().enumerate().rev().filter(|(_, i)| i.spills).take(out).for_each(|(n, _)| kept[n] = false);
    kept
}

/// The whole pixels that hold a rectangle.
pub fn outer(r: RectF) -> Rect {
    (r.0.floor() as i32, r.1.floor() as i32, r.2.ceil() as i32, r.3.ceil() as i32)
}

/// A rectangle with room around it.
pub fn around(r: RectF, by: f32) -> RectF {
    (r.0 - by, r.1 - by, r.2 + by, r.3 + by)
}

/// A strip on its way in or out. 0 is just past the screen edge, 1 is its own place.
pub fn slid(edge: Edge, r: RectF, distance: f32, out: f32) -> RectF {
    let d = distance * (1.0 - out);
    let (dx, dy) = match edge {
        Edge::Left => (-d, 0.0),
        Edge::Right => (d, 0.0),
        Edge::Top => (0.0, -d),
        Edge::Bottom => (0.0, d),
    };
    (r.0 + dx, r.1 + dy, r.2 + dx, r.3 + dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
    /// A second screen, left of and above the main one.
    const FAR: Rect = (-2560, -400, 0, 1040);

    fn icons(n: usize) -> Vec<Item> {
        vec![Item { len: 48.0, icon: true, spills: true }; n]
    }

    fn group(place: Place, items: Vec<Item>) -> Group {
        Group { place, gap: 6.0, pad: 8.0, items }
    }

    fn strip(edge: Edge, groups: Vec<Group>) -> Strip {
        Strip { edge, screen: FAR, thickness: 68.0, margin: 8.0, ends: 8.0, split: 12.0, fill: false, icon: 48.0, grow: 1.6, reach: 120.0, mirrored: false, groups }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.05
    }

    fn inside(r: RectF, s: Rect) -> bool {
        r.0 >= s.0 as f32 - 0.05 && r.1 >= s.1 as f32 - 0.05 && r.2 <= s.2 as f32 + 0.05 && r.3 <= s.3 as f32 + 0.05
    }

    #[test]
    fn the_part_that_takes_the_pointer_comes_no_further_in_than_an_icon_grows() {
        let s = strip(Edge::Top, vec![group(Place::Start, icons(1))]);
        // At rest, and under a piece that does not grow, it is the background and no more.
        assert!(near(s.reach(None), s.plate().1));
        // Under a grown icon it comes as far as the icon does.
        assert!(near(s.reach(Some(76.8)), s.across(48.0, 76.8).1) && s.reach(Some(76.8)) > s.plate().1);
        // A length far past any growth, such as a wide piece's, does not carry it down the screen.
        assert!(near(s.reach(Some(340.0)), s.depth()));
        // With growth off, a thin bar stays as thin as it looks.
        let bar = Strip { thickness: 28.0, margin: 10.0, icon: 16.0, grow: 1.0, ..strip(Edge::Top, vec![group(Place::Start, icons(1))]) };
        assert!(near(bar.reach(Some(340.0)), 38.0));
    }

    #[test]
    fn groups_go_where_they_belong_on_every_edge() {
        for edge in EDGES {
            let s = strip(edge, vec![group(Place::Center, icons(5)), group(Place::End, icons(3)), group(Place::Start, icons(1)), group(Place::End, icons(1))]);
            let l = s.lay();
            let mid = |i: usize| (l.groups[i].span.0 + l.groups[i].span.1) / 2.0;
            assert!(near(mid(0), s.length() / 2.0));
            assert!(near(l.groups[2].span.0, 8.0));
            // The ones at the end keep their order, and the last one ends there.
            assert!(near(l.groups[3].span.1, s.length() - 8.0) && near(l.groups[1].span.1 + 12.0, l.groups[3].span.0));
            for g in &l.groups {
                let r = s.rect(g.span, s.plate());
                assert!(inside(r, FAR), "{edge:?} {r:?}");
                let (w, h) = (r.2 - r.0, r.3 - r.1);
                assert!(near(if is_side(edge) { w } else { h }, 68.0));
            }
            assert_eq!(l.squeeze, 1.0);
        }
        let r = strip(Edge::Right, vec![]).rect((10.0, 20.0), (8.0, 76.0));
        assert_eq!(r, (-76.0, -390.0, -8.0, -380.0));
    }

    #[test]
    fn what_is_in_the_middle_of_the_strip_lies_on_whole_pixels() {
        // 64 and 44 on a screen of 125%, which are 80 and 55.
        let s = Strip { thickness: 80.0, margin: 10.0, icon: 55.0, ..strip(Edge::Left, Vec::new()) };
        let (rest, grown) = (s.across(55.0, 55.0), s.across(55.0, 70.4));
        assert_eq!((rest.0.fract(), rest.1.fract(), grown.0), (0.0, 0.0, rest.0));
    }

    #[test]
    fn a_point_and_its_place_agree() {
        for edge in EDGES {
            for mirrored in [false, true] {
                let s = Strip { mirrored, ..strip(edge, vec![]) };
                let r = s.rect((100.0, 101.0), (3.0, 4.0));
                let (along, across) = s.point((r.0 as i32, r.1 as i32));
                assert!(near(along, 100.5) && near(across, 3.5), "{edge:?} {mirrored} {along} {across}");
            }
        }
    }

    #[test]
    fn right_to_left_mirrors_only_along_the_top_and_bottom() {
        let of = |edge, mirrored| {
            let s = Strip { mirrored, ..strip(edge, vec![group(Place::Start, icons(1))]) };
            s.rect(s.lay().groups[0].span, s.plate())
        };
        assert!(near(of(Edge::Top, false).0, -2552.0) && near(of(Edge::Top, true).2, -8.0));
        assert_eq!(of(Edge::Left, false), of(Edge::Left, true));
    }

    #[test]
    fn the_middle_gives_way_to_the_ends() {
        let s = strip(Edge::Bottom, vec![group(Place::Start, icons(30)), group(Place::Center, icons(8)), group(Place::End, icons(2))]);
        let l = s.lay();
        assert_eq!(l.squeeze, 1.0);
        assert!(near(l.groups[1].span.0, l.groups[0].span.1 + 12.0));
        assert!(l.groups[1].span.1 + 12.0 <= l.groups[2].span.0);
    }

    #[test]
    fn too_many_icons_get_smaller_and_then_overflow() {
        for n in [40, 60, 90, 300] {
            let clock = Item { len: 90.0, icon: false, spills: false };
            let s = strip(Edge::Left, vec![group(Place::Center, icons(n)), group(Place::End, vec![clock])]);
            let l = s.lay();
            assert!(l.squeeze < 1.0 && l.squeeze >= SMALLEST);
            let shown = l.groups[0].items.iter().flatten().count();
            assert_eq!(l.groups[0].more.is_some(), shown < n);
            assert!(shown > 20);
            // The clock is whole and nothing overlaps or leaves the screen.
            assert!(near(l.groups[1].span.1 - l.groups[1].span.0, 106.0));
            assert!(l.groups[0].span.0 >= 7.9 && l.groups[0].span.1 + 12.0 <= l.groups[1].span.0 + 0.05);
            // The first ones stay.
            assert!(l.groups[0].items[..shown].iter().all(|i| i.is_some()));
        }
    }

    #[test]
    fn nothing_that_must_stay_is_dropped_however_small_the_screen() {
        let clock = Item { len: 90.0, icon: false, spills: false };
        let s = Strip { screen: (0, 0, 50, 50), ..strip(Edge::Bottom, vec![group(Place::Start, vec![clock; 3]), group(Place::Center, icons(4))]) };
        let l = s.lay();
        assert!(l.groups[0].items.iter().all(|i| i.is_some()));
        assert_eq!(l.groups[1].items.iter().flatten().count(), 0);
    }

    #[test]
    fn an_empty_group_takes_no_room() {
        let s = strip(Edge::Top, vec![group(Place::Start, vec![]), group(Place::Start, icons(1))]);
        let l = s.lay();
        assert!(l.groups[0].is_empty() && near(l.groups[1].span.0, 8.0));
        assert_eq!(s.zones(&l, 40.0)[0], None);
        assert_eq!(strip(Edge::Top, vec![]).lay().back, None);
    }

    #[test]
    fn each_part_of_the_edge_brings_its_own_group() {
        // The owner's own example: apps in the middle of the right edge, tray at the bottom.
        let s = strip(Edge::Right, vec![group(Place::Center, icons(6)), group(Place::End, icons(3))]);
        let l = s.lay();
        let z = s.zones(&l, 48.0);
        let shows = |y: f32| z.iter().map(|z| z.is_some_and(|z| y >= z.0 && y < z.1)).collect::<Vec<_>>();
        assert_eq!(shows(s.length() / 2.0), [true, false]);
        assert_eq!(shows(s.length() - 1.0), [false, true]);
        assert_eq!(shows(100.0), [false, false]);
        // Neighbours share the gap, and never the same place.
        let s = strip(Edge::Bottom, vec![group(Place::Center, icons(2)), group(Place::Center, icons(2))]);
        let z = s.zones(&s.lay(), 48.0);
        assert_eq!(z[0].unwrap().1, z[1].unwrap().0);
    }

    fn grown(s: &Strip, at: f32, strength: f32) -> (Laid, Laid) {
        let l = s.lay();
        let g = l.groups[0].clone();
        let icons: Vec<bool> = s.groups[0].items.iter().map(|i| i.icon).collect();
        let big = s.grown(&g, &icons, at, strength);
        (g, big)
    }

    #[test]
    fn neighbours_swell_and_make_room() {
        let s = strip(Edge::Bottom, vec![group(Place::Center, icons(9))]);
        let mid = s.length() / 2.0;
        let (rest, big) = grown(&s, mid, 1.0);
        let size = |g: &Laid, i: usize| g.items[i].map(|s| s.1 - s.0).unwrap();
        // The one under the pointer is the largest, and the same on both sides of it.
        assert!(size(&big, 4) > 70.0 && size(&big, 4) <= 48.0 * 1.6);
        for i in 0..4 {
            // Two that are both out of reach differ by a rounding error.
            assert!(size(&big, i) <= size(&big, i + 1) + 0.01 && near(size(&big, i), size(&big, 8 - i)));
        }
        assert!(near(size(&big, 0), 48.0));
        for w in big.items.windows(2) {
            assert!(near(w[1].unwrap().0 - w[0].unwrap().1, 6.0));
        }
        // The background grows with it: by the whole reach, on both sides alike.
        assert!(near((big.span.1 - big.span.0) - (rest.span.1 - rest.span.0), sizes_added(&rest, &big)));
    }

    fn sizes_added(a: &Laid, b: &Laid) -> f32 {
        let sum = |g: &Laid| g.items.iter().flatten().map(|s| s.1 - s.0).sum::<f32>();
        sum(b) - sum(a)
    }

    #[test]
    fn growth_is_smooth_and_stays_under_the_pointer() {
        let clock = Item { len: 90.0, icon: false, spills: false };
        let mut items = icons(8);
        items.insert(3, clock);
        let s = strip(Edge::Bottom, vec![group(Place::Center, items)]);
        let rest = s.lay().groups[0].clone();
        let mut last: Option<Laid> = None;
        // Off the whole pixels, where a rounding error decides which side a point is on.
        let mut x = rest.span.0 + 0.25;
        while x < rest.span.1 {
            let (_, big) = grown(&s, x, 1.0);
            // What the pointer is on at rest is drawn within a few pixels of it: most beside
            // the text, which does not grow.
            if let Some(n) = rest.items.iter().position(|i| i.is_some_and(|i| x >= i.0 && x < i.1)) {
                let (was, now) = (rest.items[n].unwrap(), big.items[n].unwrap());
                let drawn = now.0 + (x - was.0) / (was.1 - was.0) * (now.1 - now.0);
                assert!((drawn - x).abs() < 4.5, "at {x}: {drawn}");
            }
            assert!(near(big.items[3].map(|i| i.1 - i.0).unwrap(), 90.0));
            if let Some(last) = last {
                for (a, b) in last.items.iter().zip(&big.items) {
                    assert!((a.unwrap().0 - b.unwrap().0).abs() < 1.0, "a jump at {x}");
                }
            }
            last = Some(big);
            x += 0.5;
        }
        // Nothing grows without strength, or with growth turned off.
        assert_eq!(grown(&s, rest.span.0 + 50.0, 0.0).1, rest);
        assert_eq!(grown(&Strip { grow: 1.0, ..s }, rest.span.0 + 50.0, 1.0).1, rest);
    }

    /// The owner's strip: icons of 32 with 6 between, growing to 160% over two and a half.
    fn narrow() -> Strip {
        let items = vec![Item { len: 32.0, icon: true, spills: true }; 12];
        Strip { thickness: 44.0, margin: 10.0, icon: 32.0, reach: 80.0, ..strip(Edge::Right, vec![Group { place: Place::Center, gap: 6.0, pad: 8.0, items }]) }
    }

    #[test]
    fn icons_far_from_the_pointer_stand_still_while_it_crosses_others() {
        let s = narrow();
        let rest = s.lay().groups[0].clone();
        let (from, to) = (rest.items[3].unwrap().0, rest.items[8].unwrap().1);
        let (mut low, mut high) = (f32::MAX, f32::MIN);
        let mut x = from;
        while x < to {
            let big = grown(&s, x, 1.0).1;
            // The first and the last are out of reach all the way.
            let (first, last) = (big.items[0].unwrap(), big.items[11].unwrap());
            assert!(near(first.1 - first.0, 32.0) && near(last.1 - last.0, 32.0));
            (low, high) = (low.min(first.0), high.max(first.0));
            assert!(near(last.1 - first.0, big.span.1 - big.span.0 - 16.0));
            x += 0.5;
        }
        // Held at the very point under the pointer they went 3 pixels to and fro at each gap.
        assert!(high - low < 0.75, "{low} to {high}");
    }

    #[test]
    fn where_growth_is_measured_from_does_not_move_with_it() {
        for edge in EDGES {
            let s = Strip { edge, ..narrow() };
            let rest = s.lay().groups[0].clone();
            let at = |along: f32, across: f32| {
                let r = s.rect((along, along + 1.0), (across, across + 1.0));
                (r.0.floor() as i32, r.1.floor() as i32)
            };
            let top = rest.items[0].unwrap();
            let big = grown(&s, top.0 + 30.0, 1.0).1;
            // The row is drawn further out than it rests, and that part does not count.
            assert!(big.span.0 < rest.span.0 - 5.0);
            let beside = at(rest.span.0 - 3.0, 30.0);
            assert!(s.hit(&big, beside).is_some() && s.over(&rest, beside).is_none(), "{edge:?}");
            // On an icon, between two, and on the part of a grown one that stands out of the strip.
            for (along, across) in [(top.0 + 30.0, 30.0), (top.1 + 3.0, 30.0), (top.1 + 3.0, 60.0)] {
                assert!(near(s.over(&rest, at(along, across)).unwrap(), along + 0.5), "{edge:?} {along} {across}");
            }
            assert_eq!(s.over(&rest, at(top.0 + 30.0, s.depth() + 2.0)), None);
            // One for each item and one for the overflow button, and most where the pointer is.
            let more = s.swell(&rest, &[true; 12], top.0 + 16.0);
            assert!(more.len() == 13 && more[0] > 18.0 && more[1] < more[0] && more[6] == 0.0 && more[12] == 0.0);
        }
    }

    #[test]
    fn a_pointer_that_comes_back_elsewhere_moves_nothing_at_first() {
        let s = narrow();
        let rest = s.lay().groups[0].clone();
        let (a, b) = (rest.items[2].unwrap().0 + 10.0, rest.items[9].unwrap().0 + 10.0);
        let more: Vec<f32> = s.swell(&rest, &[true; 12], a).iter().map(|m| m * 0.7).collect();
        let shown = s.swollen(&rest, &more, a, 0.0);
        assert!((s.swollen(&rest, &more, b, 0.0).span.0 - shown.span.0).abs() > 5.0);
        let kept = s.swollen(&rest, &more, b, s.slipped(&rest, &shown, &more, b));
        assert!(kept.items.iter().zip(&shown.items).all(|(a, b)| near(a.unwrap().0, b.unwrap().0) && near(a.unwrap().1, b.unwrap().1)));
        // With nothing grown it is at rest wherever the pointer was.
        assert_eq!(s.swollen(&rest, &[0.0; 13], b, 0.0), rest);
    }

    #[test]
    fn growth_stays_on_the_edge() {
        for place in [Place::Start, Place::End] {
            let s = strip(Edge::Right, vec![group(place, icons(6))]);
            let g = s.lay().groups[0].span;
            for at in [g.0 + 10.0, (g.0 + g.1) / 2.0, g.1 - 10.0] {
                let (_, big) = grown(&s, at, 1.0);
                assert!(big.span.0 >= 7.9 && big.span.1 <= s.length() - 7.9, "{place:?} {:?}", big.span);
            }
        }
    }

    #[test]
    fn finds_what_is_under_the_pointer() {
        for edge in EDGES {
            let s = strip(edge, vec![group(Place::Center, icons(5))]);
            let l = s.lay();
            let g = &l.groups[0];
            let i = g.items[2].unwrap();
            let at = |along: f32, across: f32| {
                let r = s.rect((along, along + 1.0), (across, across + 1.0));
                (r.0.floor() as i32, r.1.floor() as i32)
            };
            assert_eq!(s.hit(g, at(i.0 + 5.0, 30.0)), Some(Hit::Item(2)));
            // Against the very edge of the screen as well.
            assert_eq!(s.hit(g, at(i.0 + 5.0, 0.0)), Some(Hit::Item(2)));
            assert_eq!(s.hit(g, at(i.1 + 2.0, 30.0)), Some(Hit::Between));
            assert_eq!(s.hit(g, at(i.0 + 5.0, 90.0)), None);
            let icons = [true; 5];
            let big = s.grown(g, &icons, i.0 + 24.0, 1.0);
            // The part that stands out of the background counts, but not the air beside it.
            assert_eq!(s.hit(&big, at(i.0 + 24.0, 85.0)), Some(Hit::Item(2)));
            assert_eq!(s.hit(&big, at(big.items[0].unwrap().0 + 3.0, 85.0)), None);
            assert_eq!(s.hit(g, at(g.span.0 - 20.0, 30.0)), None);
        }
    }

    #[test]
    fn slides_off_its_own_edge() {
        let r = (100.0, 100.0, 200.0, 150.0);
        assert_eq!(slid(Edge::Top, r, 80.0, 0.0), (100.0, 20.0, 200.0, 70.0));
        assert_eq!(slid(Edge::Right, r, 80.0, 0.5), (140.0, 100.0, 240.0, 150.0));
        assert_eq!(slid(Edge::Bottom, r, 80.0, 1.0), r);
    }
}
