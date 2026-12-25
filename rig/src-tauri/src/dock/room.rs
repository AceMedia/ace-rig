//! Room for strips that always show: windows maximise beside them.
//!
//! Windows' own way is an app bar registered with Explorer. It is not used, because Explorer
//! counts its own taskbar in as well, and that one is tucked away: each sum it makes would give
//! the taskbar its strip back. The taskbar code already sets the work area and keeps it set, so
//! the room for the dock is one more number in the same place, and nothing fights over it.
//!
//! What was taken is noted in a file before it is taken. The guard process reads that note, so a
//! crash does not leave a strip of the desktop unused.

use super::model::{Dock, Screens, Show};
use crate::taskbar::{Edge, Rect};
use serde::{Deserialize, Serialize};
#[cfg(not(test))]
use std::sync::Mutex;

/// How much is taken on the left, top, right and bottom.
pub type Sides = [i32; 4];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub screen: Rect,
    pub sides: Sides,
}

#[derive(Default)]
struct Held {
    /// What the dock wants free now.
    wanted: Vec<Room>,
    /// What it has taken. None until the note was read.
    taken: Option<Vec<Room>>,
    /// Work areas a maximised window on a screen may still have the size of.
    old: Vec<(Rect, Rect)>,
}

#[cfg(not(test))]
fn held<T>(f: impl FnOnce(&mut Held) -> T) -> T {
    static HELD: Mutex<Held> = Mutex::new(Held { wanted: Vec::new(), taken: None, old: Vec::new() });
    f(&mut HELD.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Tests run side by side and each has a desktop of its own, so each has its own of this too.
#[cfg(test)]
fn held<T>(f: impl FnOnce(&mut Held) -> T) -> T {
    thread_local!(static HELD: std::cell::RefCell<Held> = std::cell::RefCell::default());
    HELD.with(|h| f(&mut h.borrow_mut()))
}

/// Room is only for a dock that stands: its worker may still ask for some after it was let go.
#[cfg(not(test))]
fn may_have() -> bool {
    super::stands()
}

#[cfg(test)]
thread_local!(pub static STANDS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) });

#[cfg(test)]
fn may_have() -> bool {
    STANDS.get()
}
fn side(edge: Edge) -> usize {
    match edge {
        Edge::Left => 0,
        Edge::Top => 1,
        Edge::Right => 2,
        Edge::Bottom => 3,
    }
}

/// Whether a strip belongs on a screen.
pub fn here(screens: Screens, main: bool) -> bool {
    match screens {
        Screens::Main => main,
        Screens::Others => !main,
        Screens::All => true,
    }
}

/// `screens`: rectangle, whether it is the main one, and its scaling. Only a strip that always
/// shows keeps windows away.
pub fn plan(dock: &Dock, screens: &[(Rect, bool, f32)]) -> Vec<Room> {
    let mut rooms = Vec::new();
    if !dock.on {
        return rooms;
    }
    for (screen, main, scale) in screens {
        let mut sides = [0; 4];
        for s in dock.strips.iter().filter(|s| s.reserve && here(s.screens, *main)) {
            if s.groups.iter().any(|g| g.show.unwrap_or(s.show) == Show::Always && !g.pieces.is_empty()) {
                let i = side(s.edge);
                sides[i] = sides[i].max(((s.thickness + s.margin) as f32 * scale).round() as i32);
            }
        }
        // Never so much that no window fits any more.
        let (w, h) = (screen.2 - screen.0, screen.3 - screen.1);
        let sides = [sides[0].min(w / 4), sides[1].min(h / 4), sides[2].min(w / 4), sides[3].min(h / 4)];
        if sides != [0; 4] {
            rooms.push(Room { screen: *screen, sides });
        }
    }
    rooms
}

/// The work area with the dock's room taken from it. `had` is what it took before: a side with
/// exactly that much missing is ours to change, and anything else belongs to another program.
pub fn fit(work: Rect, screen: Rect, had: Sides, wants: Sides) -> Rect {
    let missing = [work.0 - screen.0, work.1 - screen.1, screen.2 - work.2, screen.3 - work.3];
    let mut keep = [0; 4];
    for i in 0..4 {
        let theirs = if had[i] > 0 && missing[i] == had[i] { 0 } else { missing[i].max(0) };
        keep[i] = theirs.max(wants[i]);
    }
    (screen.0 + keep[0], screen.1 + keep[1], screen.2 - keep[2], screen.3 - keep[3])
}

/// Where a maximised window belongs in a new work area, or None if it did not fill one of the
/// old ones. Windows lets it hang over by the same border on every side.
pub fn refit(win: Rect, olds: &[Rect], new: Rect) -> Option<Rect> {
    const BORDER: std::ops::RangeInclusive<i32> = 0..=48;
    let even = |a: Rect| {
        let over = [a.0 - win.0, a.1 - win.1, win.2 - a.2, win.3 - a.3];
        let (low, high) = (*over.iter().min()?, *over.iter().max()?);
        (high - low <= 2 && BORDER.contains(&low)).then_some(low)
    };
    if even(new).is_some() {
        return None;
    }
    let b = olds.iter().find_map(|a| even(*a))?;
    Some((new.0 - b, new.1 - b, new.2 + b, new.3 + b))
}

pub fn remember(screen: Rect, area: Rect) {
    const MOST: usize = 16;
    held(|h| {
        if !h.old.contains(&(screen, area)) {
            h.old.push((screen, area));
            let n = h.old.len();
            h.old.drain(..n.saturating_sub(MOST));
        }
    });
}

pub fn olds(screen: Rect) -> Vec<Rect> {
    held(|h| h.old.iter().filter(|o| o.0 == screen).map(|o| o.1).collect())
}

pub fn want(rooms: Vec<Room>) {
    held(|h| h.wanted = rooms);
}

pub fn wanted(screen: Rect) -> Sides {
    if !may_have() {
        return [0; 4];
    }
    held(|h| h.wanted.iter().find(|r| r.screen == screen).map_or([0; 4], |r| r.sides))
}

/// What is taken now, or what an earlier run left taken.
pub fn taken() -> Vec<Room> {
    held(|h| h.taken.get_or_insert_with(load).clone())
}

pub fn had(screen: Rect) -> Sides {
    taken().iter().find(|r| r.screen == screen).map_or([0; 4], |r| r.sides)
}

/// Notes what is about to be taken on a screen. False if it could not be written, and then it
/// must not be taken.
pub fn note(screen: Rect, sides: Sides) -> bool {
    held(|h| {
        let now = h.taken.get_or_insert_with(load);
        let mut all: Vec<Room> = now.iter().filter(|r| r.screen != screen).copied().collect();
        if sides != [0; 4] {
            all.push(Room { screen, sides });
        }
        if now.len() == all.len() && now.iter().all(|r| all.contains(r)) {
            return true;
        }
        if save(&all).is_err() {
            return false;
        }
        *now = all;
        true
    })
}

/// Reads the note again. The guard does this once Ace Rig is gone, when what it knows is old.
pub fn reload() {
    let now = load();
    held(|h| h.taken = Some(now));
}

fn read(file: &std::path::Path) -> Vec<Room> {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn write(file: &std::path::Path, all: &[Room]) -> std::io::Result<()> {
    if all.is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(file, serde_json::to_string(all)?)
}

/// Tests have a note of their own for each thread.
fn file() -> std::path::PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("ace-rig-test-room-{}-{:?}.json", std::process::id(), std::thread::current().id()));
    }
    crate::data_dir().join("dock-room.json")
}

fn load() -> Vec<Room> {
    read(&file())
}

fn save(all: &[Room]) -> std::io::Result<()> {
    write(&file(), all)
}
#[cfg(test)]
mod tests {
    use super::super::model::{preset, Strip};
    use super::*;

    const S: Rect = (0, 0, 2560, 1440);

    #[test]
    fn no_room_for_a_dock_that_does_not_stand() {
        let room = || vec![Room { screen: S, sides: [0, 0, 76, 0] }];
        want(room());
        assert_eq!(wanted(S), [0, 0, 76, 0]);
        STANDS.set(false);
        // Its worker asks once more after the dock was let go.
        want(room());
        assert_eq!(wanted(S), [0; 4]);
    }

    #[test]
    fn only_strips_that_always_show_take_room() {
        let mut d = Dock { on: true, strips: preset("macos").unwrap(), ..Dock::default() };
        let screens = [(S, true, 1.0), ((-1920, 0, 0, 1080), false, 1.5)];
        assert_eq!(plan(&d, &screens), [Room { screen: S, sides: [0, 28, 0, 0] }]);
        d.strips[0].screens = Screens::All;
        d.strips[0].reserve = true;
        // It hides, so windows go under it.
        assert_eq!(plan(&d, &screens).len(), 1);
        d.strips[0].show = Show::Always;
        assert_eq!(plan(&d, &screens)[1].sides, [0, 0, 0, 114]);
        d.on = false;
        assert!(plan(&d, &screens).is_empty());
    }

    #[test]
    fn never_the_whole_screen() {
        let strip = |edge| Strip { edge, thickness: 200, margin: 80, ..preset("kde").unwrap().remove(0) };
        let d = Dock { on: true, strips: vec![strip(Edge::Left), strip(Edge::Right)], ..Dock::default() };
        let r = plan(&d, &[((0, 0, 800, 600), true, 3.0)]);
        assert_eq!(r[0].sides, [200, 0, 200, 0]);
    }

    #[test]
    fn takes_and_gives_back_only_its_own() {
        let taken = fit(S, S, [0; 4], [0, 28, 0, 76]);
        assert_eq!(taken, (0, 28, 2560, 1364));
        assert_eq!(fit(taken, S, [0, 28, 0, 76], [0, 28, 0, 76]), taken);
        // Smaller again, and all of it back.
        assert_eq!(fit(taken, S, [0, 28, 0, 76], [0, 0, 0, 48]), (0, 0, 2560, 1392));
        assert_eq!(fit(taken, S, [0, 28, 0, 76], [0; 4]), S);
        // Another program's bar on the left stays, and so does a larger one on the same side.
        let theirs = (100, 40, 2560, 1440);
        assert_eq!(fit(theirs, S, [0; 4], [0, 28, 0, 0]), theirs);
        assert_eq!(fit(theirs, S, [0, 28, 0, 0], [0; 4]), theirs);
    }

    #[test]
    fn maximised_windows_follow_on_every_side_at_once() {
        let grow = |r: Rect, b: i32| (r.0 - b, r.1 - b, r.2 + b, r.3 + b);
        let new = (0, 28, 2560, 1364);
        for b in [0, 8, 11] {
            assert_eq!(refit(grow(S, b), &[S], new), Some(grow(new, b)));
            assert_eq!(refit(grow(new, b), &[S], new), None);
            assert_eq!(refit(grow(new, b), &[new], S), Some(grow(S, b)));
        }
        // One that limits its own size is left alone.
        assert_eq!(refit((-8, -8, 1200, 1448), &[S], new), None);
    }
}
