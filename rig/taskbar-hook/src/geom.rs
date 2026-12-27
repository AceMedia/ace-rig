//! Where the taskbar goes. Plain arithmetic, no Windows calls, so it is tested directly.

/// Pixels on the desktop.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl Rect {
    pub const fn new(l: i32, t: i32, r: i32, b: i32) -> Self {
        Rect { l, t, r, b }
    }
    pub fn w(&self) -> i32 {
        self.r - self.l
    }
    pub fn h(&self) -> i32 {
        self.b - self.t
    }
    pub fn is_sane(&self) -> bool {
        let ok = |v: i32| (-100_000..=100_000).contains(&v);
        ok(self.l) && ok(self.t) && ok(self.r) && ok(self.b) && self.w() > 0 && self.h() > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    pub fn vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
}

/// The smallest and largest thickness, in pixels at 100% scaling.
pub const MIN_THICKNESS: u32 = 32;
pub const MAX_THICKNESS: u32 = 400;

pub fn scale(px: u32, dpi: u32) -> i32 {
    ((px as u64 * dpi as u64 + 48) / 96) as i32
}

pub fn unscale(px: i32, dpi: u32) -> u32 {
    ((px.max(0) as u64 * 96 + dpi as u64 / 2) / dpi.max(1) as u64) as u32
}

/// Real pixels at one scaling as real pixels at another.
pub fn rescale(px: i32, from: u32, to: u32) -> i32 {
    let from = from.max(1) as i64;
    ((px as i64 * to as i64 + from / 2) / from) as i32
}

/// The largest thickness allowed on this screen, in real pixels.
pub fn limit(px: i32, screen: Rect, edge: Edge, dpi: u32) -> i32 {
    let across = if edge.vertical() { screen.w() } else { screen.h() };
    let max = scale(MAX_THICKNESS, dpi).min(across / 2);
    px.clamp(scale(MIN_THICKNESS, dpi).min(max), max)
}

/// The screen edge the bar belongs to. It may be slid partly or fully off the screen.
/// None when it does not look docked: then nothing should be changed.
pub fn edge_of(bar: Rect, screen: Rect) -> Option<Edge> {
    if !bar.is_sane() || !screen.is_sane() {
        return None;
    }
    let far = |a: i32, b: i32| (a - b).abs();
    if bar.h() > bar.w() {
        Some(if far(bar.l, screen.l) <= far(bar.r, screen.r) { Edge::Left } else { Edge::Right })
    } else if bar.w() > bar.h() {
        Some(if far(bar.t, screen.t) <= far(bar.b, screen.b) { Edge::Top } else { Edge::Bottom })
    } else {
        None
    }
}

pub fn thickness_of(bar: Rect, edge: Edge) -> i32 {
    if edge.vertical() {
        bar.w()
    } else {
        bar.h()
    }
}

/// How far the bar reaches into the screen from its edge; less than its thickness while it
/// is slid away.
fn reach(bar: Rect, screen: Rect, edge: Edge) -> i32 {
    match edge {
        Edge::Left => bar.r - screen.l,
        Edge::Right => screen.r - bar.l,
        Edge::Top => bar.b - screen.t,
        Edge::Bottom => screen.b - bar.t,
    }
}

/// Whether the bar is partly or fully off its edge.
pub fn slid_away(bar: Rect, screen: Rect, edge: Edge) -> bool {
    reach(bar, screen, edge) < thickness_of(bar, edge)
}

/// Whether only the sliver shows that Windows' own auto-hide leaves.
pub fn tucked(bar: Rect, screen: Rect, edge: Edge) -> bool {
    (1..=8).contains(&reach(bar, screen, edge))
}

/// The bar at the same size, right against its edge.
pub fn docked(bar: Rect, screen: Rect, edge: Edge) -> Rect {
    let mut r = bar;
    match edge {
        Edge::Left => (r.l, r.r) = (screen.l, screen.l + bar.w()),
        Edge::Right => (r.l, r.r) = (screen.r - bar.w(), screen.r),
        Edge::Top => (r.t, r.b) = (screen.t, screen.t + bar.h()),
        Edge::Bottom => (r.t, r.b) = (screen.b - bar.h(), screen.b),
    }
    r
}

/// Where the bar should be, given where Windows wants it. A bar that is slid away stays
/// slid away by the same share, and one that is right off the screen stays off it.
pub fn place(wanted: Rect, screen: Rect, edge: Edge, thickness: i32) -> Rect {
    let old = thickness_of(wanted, edge).max(1);
    let seen = reach(wanted, screen, edge);
    // Up to 4 px is the sliver an auto-hidden taskbar leaves: keep it as it is.
    let seen = if seen >= old {
        thickness
    } else if seen <= 4 {
        seen
    } else {
        (seen as i64 * thickness as i64 / old as i64) as i32
    };
    let mut r = wanted;
    match edge {
        Edge::Left => {
            r.r = screen.l + seen;
            r.l = r.r - thickness;
        }
        Edge::Right => {
            r.l = screen.r - seen;
            r.r = r.l + thickness;
        }
        Edge::Top => {
            r.b = screen.t + seen;
            r.t = r.b - thickness;
        }
        Edge::Bottom => {
            r.t = screen.b - seen;
            r.b = r.t + thickness;
        }
    }
    r
}

/// The strip along the inner edge that can be dragged.
pub fn grip(bar: Rect, edge: Edge, depth: i32) -> Rect {
    let mut g = bar;
    match edge {
        Edge::Left => g.l = bar.r - depth,
        Edge::Right => g.r = bar.l + depth,
        Edge::Top => g.t = bar.b - depth,
        Edge::Bottom => g.b = bar.t + depth,
    }
    g
}

pub fn inside(x: i32, y: i32, r: Rect) -> bool {
    x >= r.l && x < r.r && y >= r.t && y < r.b
}

/// The thickness when the inner edge is dragged to the pointer. `grab` is how far inside
/// the bar the pointer took hold.
pub fn dragged(x: i32, y: i32, screen: Rect, edge: Edge, gap: i32, grab: i32) -> i32 {
    grab - gap
        + match edge {
            Edge::Left => x - screen.l,
            Edge::Right => screen.r - x,
            Edge::Top => y - screen.t,
            Edge::Bottom => screen.b - y,
        }
}

/// The space kept free along `edge` in a work area.
pub fn inset(work: Rect, screen: Rect, edge: Edge) -> i32 {
    match edge {
        Edge::Left => work.l - screen.l,
        Edge::Right => screen.r - work.r,
        Edge::Top => work.t - screen.t,
        Edge::Bottom => screen.b - work.b,
    }
}

pub fn with_inset(work: Rect, screen: Rect, edge: Edge, px: i32) -> Rect {
    let mut w = work;
    match edge {
        Edge::Left => w.l = screen.l + px,
        Edge::Right => w.r = screen.r - px,
        Edge::Top => w.t = screen.t + px,
        Edge::Bottom => w.b = screen.b - px,
    }
    w
}

/// How large an icon is drawn, as a factor, `distance` away from the pointer. It falls off
/// smoothly and reaches 1 two and a half icons away.
pub fn magnify(distance: f64, icon: f64, percent: u32) -> f64 {
    let most = percent.clamp(100, 200) as f64 / 100.0;
    let reach = icon.max(1.0) * 2.5;
    let d = distance.abs() / reach;
    if d >= 1.0 {
        return 1.0;
    }
    1.0 + (most - 1.0) * (0.5 + 0.5 * (std::f64::consts::PI * d).cos())
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Rect = Rect::new(0, 0, 2560, 1440);

    #[test]
    fn finds_the_edge_even_when_slid_away() {
        assert_eq!(edge_of(Rect::new(2512, 0, 2560, 1440), S), Some(Edge::Right));
        assert_eq!(edge_of(Rect::new(2558, 0, 2606, 1440), S), Some(Edge::Right));
        assert_eq!(edge_of(Rect::new(-48, 0, 0, 1440), S), Some(Edge::Left));
        assert_eq!(edge_of(Rect::new(0, 1392, 2560, 1440), S), Some(Edge::Bottom));
        assert_eq!(edge_of(Rect::new(0, 0, 2560, 48), S), Some(Edge::Top));
        assert_eq!(edge_of(Rect::new(0, 0, 0, 0), S), None);
    }

    #[test]
    fn grows_inwards_on_every_edge_and_settles() {
        for (bar, want) in [
            (Rect::new(2512, 0, 2560, 1440), Rect::new(2460, 0, 2560, 1440)),
            (Rect::new(0, 0, 48, 1440), Rect::new(0, 0, 100, 1440)),
            (Rect::new(0, 0, 2560, 48), Rect::new(0, 0, 2560, 100)),
            (Rect::new(0, 1392, 2560, 1440), Rect::new(0, 1340, 2560, 1440)),
        ] {
            let e = edge_of(bar, S).unwrap();
            assert_eq!(place(bar, S, e, 100), want);
            assert_eq!(place(want, S, e, 100), want, "applying it twice changes nothing");
            assert_eq!(place(want, S, e, 48), bar, "and it goes back");
        }
    }

    #[test]
    fn a_hidden_bar_stays_hidden() {
        let off = place(Rect::new(2560, 0, 2608, 1440), S, Edge::Right, 100);
        assert_eq!(off, Rect::new(2560, 0, 2660, 1440));
        let sliver = place(Rect::new(2558, 0, 2606, 1440), S, Edge::Right, 100);
        assert_eq!(sliver.l, 2558);
        let half = place(Rect::new(2536, 0, 2584, 1440), S, Edge::Right, 100);
        assert_eq!((half.l, half.w()), (2510, 100));
    }

    #[test]
    fn dragging_follows_the_pointer_within_limits() {
        assert_eq!(dragged(2400, 700, S, Edge::Right, 0, 2), 162);
        assert_eq!(dragged(100, 700, S, Edge::Left, 0, 2), 102);
        assert_eq!(limit(5, S, Edge::Right, 96), 32);
        assert_eq!(limit(5000, S, Edge::Right, 96), 400);
        assert_eq!(limit(5000, Rect::new(0, 0, 600, 400), Edge::Bottom, 96), 200);
    }

    #[test]
    fn grip_is_on_the_inner_side() {
        assert_eq!(grip(Rect::new(2460, 0, 2560, 1440), Edge::Right, 6), Rect::new(2460, 0, 2466, 1440));
        assert_eq!(grip(Rect::new(0, 0, 2560, 48), Edge::Top, 6), Rect::new(0, 42, 2560, 48));
    }

    #[test]
    fn work_area_insets() {
        let w = Rect::new(0, 0, 2512, 1440);
        assert_eq!(inset(w, S, Edge::Right), 48);
        assert_eq!(with_inset(w, S, Edge::Right, 100), Rect::new(0, 0, 2460, 1440));
    }

    #[test]
    fn scaling_goes_both_ways() {
        for dpi in [96, 120, 144, 192] {
            for px in [32, 48, 77, 400] {
                assert_eq!(unscale(scale(px, dpi), dpi), px);
            }
        }
    }

    #[test]
    fn magnify_peaks_under_the_pointer() {
        assert_eq!(magnify(0.0, 44.0, 150), 1.5);
        assert_eq!(magnify(200.0, 44.0, 150), 1.0);
        assert!(magnify(44.0, 44.0, 150) < 1.5 && magnify(44.0, 44.0, 150) > 1.0);
        assert_eq!(magnify(0.0, 44.0, 100), 1.0);
    }
}
