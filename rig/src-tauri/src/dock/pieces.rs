//! What each piece puts on the dock. A new kind of piece needs three things: what it wants to know
//! in `Facts` (filled on the worker thread, in `host`), an arm in `put`, and what a press on it
//! does, an arm of `Target` in `host`. The layout, the drawing and the hiding know nothing of it.

use super::apps::App;
use super::model::Piece;
use super::scene::{Cell, Face, Marks};

/// What the pieces are made from, as the worker thread last found it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub apps: Vec<App>,
    pub tray: Vec<Tray>,
    /// The time, and the date.
    pub clock: Vec<String>,
}

/// A tray icon, as far as the dock shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tray {
    pub id: String,
    pub name: String,
    /// Behind the arrow on Windows' own taskbar.
    pub hidden: bool,
}

/// What a cell stands for: who gets the presses on it.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    App(String),
    Tray(String),
    /// Windows' own list of hidden icons.
    HiddenTray,
    Clock,
    Start,
    None,
}

pub const START_PICTURE: &str = "mark:start";

pub fn app_picture(id: &str) -> String {
    format!("app:{}", id.to_lowercase())
}

pub fn tray_picture(id: &str) -> String {
    format!("tray:{id}")
}

/// The cells of one piece. None for a kind this version does not draw.
pub fn put(p: &Piece, f: &Facts, side: bool) -> Vec<(Cell, Target)> {
    let cell = |key: &str, face: Face, name: &str| Cell { key: key.into(), face, name: name.into(), marks: Marks::default() };
    match p.kind.as_str() {
        "apps" => {
            let (pinned, running) = match p.word("which", &["all", "pinned", "running"]) {
                "pinned" => (true, false),
                "running" => (false, true),
                _ => (true, true),
            };
            f.apps
                .iter()
                .filter(|a| (pinned && a.pinned) || (running && !a.windows.is_empty()))
                .map(|a| {
                    let marks = Marks { open: if p.flag("dots", true) { a.windows.len() } else { 0 }, active: a.active, attention: a.attention, faint: false };
                    (Cell { marks, ..cell(&a.id, Face::Picture(app_picture(&a.id)), &a.name) }, Target::App(a.id.clone()))
                })
                .collect()
        }
        "tray" => {
            let hidden = p.flag("hidden", false);
            let mut all: Vec<_> = f.tray.iter().filter(|t| hidden || !t.hidden).map(|t| (cell(&t.id, Face::Picture(tray_picture(&t.id)), &t.name), Target::Tray(t.id.clone()))).collect();
            if !hidden && f.tray.iter().any(|t| t.hidden) {
                let more = (cell("hidden", Face::Text(vec!["\u{2026}".into()]), "Hidden icons"), Target::HiddenTray);
                all.insert(0, more);
            }
            all
        }
        "clock" => {
            let lines = if p.flag("date", true) { f.clock.clone() } else { f.clock.iter().take(1).cloned().collect() };
            if lines.is_empty() {
                return Vec::new();
            }
            let name = lines.join(", ");
            // Down a side there is only room for the two below each other.
            let lines = if side || p.flag("stacked", false) { lines } else { vec![lines.join("  ")] };
            vec![(cell("clock", Face::Text(lines), &name), Target::Clock)]
        }
        "launcher" => vec![(cell("start", Face::Picture(START_PICTURE.into()), "Start"), Target::Start)],
        "spacer" => vec![(cell("space", Face::Space(p.number("size", 12, 1, 400)), ""), Target::None)],
        "divider" => vec![(cell("line", Face::Divider, ""), Target::None)],
        _ => Vec::new(),
    }
}

/// All of a group: its cells with the piece each belongs to. A divider with nothing on one side
/// of it is left out, as when a piece beside it has nothing to show.
pub fn group(pieces: &[Piece], f: &Facts, side: bool) -> Vec<(Cell, Target, usize)> {
    let mut all: Vec<(Cell, Target, usize)> = Vec::new();
    for (n, p) in pieces.iter().enumerate() {
        for (c, t) in put(p, f, side) {
            let after_nothing = !all.last().is_some_and(|l| l.0.face != Face::Divider);
            if c.face != Face::Divider || !after_nothing {
                all.push((c, t, n));
            }
        }
    }
    while all.last().is_some_and(|l| l.0.face == Face::Divider) {
        all.pop();
    }
    all
}

/// The sign on the Start button, four squares, so that no picture of Windows' own is used.
pub fn start_mark(side: u32) -> super::pixels::Pixels {
    let mut data = vec![0u8; (side * side * 4) as usize];
    let (edge, gap) = (side / 6, (side / 16).max(1));
    let mid = side / 2;
    for y in edge..side - edge {
        for x in edge..side - edge {
            let near = |v: u32| (v as i32 - mid as i32).unsigned_abs() < gap;
            if !near(x) && !near(y) {
                let at = ((y * side + x) * 4) as usize;
                data[at..at + 4].copy_from_slice(&[0xf4, 0xf2, 0xf0, 0xff]);
            }
        }
    }
    super::pixels::Pixels { width: side, height: side, data }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn piece(kind: &str, options: serde_json::Value) -> Piece {
        serde_json::from_value(json!({ "kind": kind, "options": options })).unwrap()
    }

    fn facts() -> Facts {
        let app = |id: &str, pinned: bool, windows: &[isize]| App { id: id.into(), name: id.into(), pinned, windows: windows.into(), ..App::default() };
        let tray = |id: &str, hidden| Tray { id: id.into(), name: id.into(), hidden };
        Facts { apps: vec![app("Mail", true, &[]), app("web", true, &[1, 2]), app("chat", false, &[3])], tray: vec![tray("a", false), tray("b", true)], clock: vec!["12:30".into(), "2/1/2026".into()] }
    }

    fn keys(all: &[(Cell, Target)]) -> Vec<&str> {
        all.iter().map(|c| c.0.key.as_str()).collect()
    }

    #[test]
    fn apps_as_the_user_wants_them() {
        let f = facts();
        let of = |which: &str| put(&piece("apps", json!({ "which": which })), &f, false);
        assert_eq!(keys(&of("all")), ["Mail", "web", "chat"]);
        assert_eq!(keys(&of("pinned")), ["Mail", "web"]);
        assert_eq!(keys(&of("running")), ["web", "chat"]);
        assert_eq!(of("all")[1].0.marks.open, 2);
        assert_eq!(of("all")[0].0.face, Face::Picture("app:mail".into()));
        assert_eq!(put(&piece("apps", json!({ "dots": false })), &f, false)[1].0.marks.open, 0);
    }

    #[test]
    fn hidden_tray_icons_are_behind_a_button() {
        let f = facts();
        assert_eq!(keys(&put(&piece("tray", json!({})), &f, false)), ["hidden", "a"]);
        assert_eq!(keys(&put(&piece("tray", json!({ "hidden": true })), &f, false)), ["a", "b"]);
    }

    #[test]
    fn the_clock_stands_in_two_lines_down_a_side() {
        let f = facts();
        let lines = |options, side| match &put(&piece("clock", options), &f, side)[0].0.face {
            Face::Text(l) => l.clone(),
            _ => panic!(),
        };
        assert_eq!(lines(json!({}), true), ["12:30", "2/1/2026"]);
        assert_eq!(lines(json!({}), false), ["12:30  2/1/2026"]);
        assert_eq!(lines(json!({ "date": false }), false), ["12:30"]);
    }

    #[test]
    fn dividers_never_stand_alone() {
        let f = facts();
        let of = |kinds: &[&str]| group(&kinds.iter().map(|k| Piece::of(k)).collect::<Vec<_>>(), &f, false).iter().map(|c| c.0.key.clone()).collect::<Vec<_>>();
        assert_eq!(of(&["divider", "launcher", "divider", "folder", "divider", "clock", "divider"]), ["start", "line", "clock"]);
        assert!(of(&["divider", "bin"]).is_empty());
    }

    #[test]
    fn the_start_sign_is_four_squares() {
        let m = start_mark(48);
        let solid = |x: u32, y: u32| m.data[((y * 48 + x) * 4 + 3) as usize] == 255;
        assert!(solid(12, 12) && solid(36, 12) && solid(12, 36) && solid(36, 36));
        assert!(!solid(24, 24) && !solid(24, 12) && !solid(0, 0));
    }
}
