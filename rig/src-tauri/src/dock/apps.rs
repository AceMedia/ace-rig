//! The apps on the dock: which there are, in what order, and what a click does. The windows come
//! from `shell`, and `shell` carries out the answer.

use super::model::Pin;
use crate::taskbar::Rect;

/// One window of an app, as Alt+Tab would list it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub id: isize,
    /// The AppUserModelID, or the program's path in lower case.
    pub app: String,
    pub path: String,
    pub title: String,
    pub rect: Rect,
    pub minimised: bool,
    /// It fills its screen without a frame.
    pub full: bool,
    /// On another virtual desktop.
    pub elsewhere: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub path: String,
    /// The one used last comes first.
    pub windows: Vec<isize>,
    pub pinned: bool,
    pub active: bool,
    pub attention: bool,
    /// From the titles of its windows, see `signs`.
    pub badge: u32,
    pub progress: Option<u8>,
}

/// Apps are the same if only the case differs: Windows does not mind either.
pub fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}

/// "C:\Tools\my-app.exe" is "my-app" until something better is known.
pub fn stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |f| f.0).to_string()
}

/// Pinned apps in the user's order, then the others in the order they were first seen, so that
/// an icon never moves because another window came to the front. `order` remembers that.
pub fn merge(pins: &[Pin], windows: &[Window], front: isize, attention: &[isize], order: &mut Vec<String>, everywhere: bool) -> Vec<App> {
    let mine = |id: &str| -> Vec<&Window> { windows.iter().filter(|w| same(&w.app, id) && (everywhere || !w.elsewhere)).collect() };
    order.retain(|id| windows.iter().any(|w| same(&w.app, id)));
    for w in windows {
        if !order.iter().any(|id| same(id, &w.app)) {
            order.push(w.app.clone());
        }
    }
    let app = |id: &str, name: String, path: &str, pinned: bool| {
        let all = mine(id);
        App {
            id: id.into(),
            name,
            path: path.into(),
            active: all.iter().any(|w| w.id == front),
            attention: all.iter().any(|w| attention.contains(&w.id)),
            windows: all.iter().map(|w| w.id).collect(),
            badge: all.iter().map(|w| super::signs::count_in(&w.title)).max().unwrap_or(0),
            progress: None,
            pinned,
        }
    };
    let mut apps: Vec<App> = pins.iter().map(|p| app(&p.id, if p.name.is_empty() { stem(&p.path) } else { p.name.clone() }, &p.path, true)).collect();
    for id in order.iter().filter(|id| !pins.iter().any(|p| same(&p.id, id))) {
        let Some(first) = mine(id).first().copied() else { continue };
        apps.push(app(id, stem(&first.path), &first.path, false));
    }
    apps
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Left,
    Middle,
    /// Left with Shift, as on Windows' taskbar.
    Another,
    /// Notches, away from the user is positive.
    Wheel(i32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Start,
    Switch(isize),
    Minimise(isize),
    Close(Vec<isize>),
    /// Show its windows to choose from.
    Choose,
    Pin,
    Unpin,
}

pub const CLICKS: [&str; 3] = ["switch", "cycle", "choose"];
pub const MIDDLES: [&str; 3] = ["another", "close", "nothing"];

/// What a press on an app does. `click` and `middle` are the user's choices from the lists above.
pub fn act(app: &App, press: Press, front: isize, minimised: &dyn Fn(isize) -> bool, click: &str, middle: &str) -> Act {
    // By number and not by use, or going round would only ever swap the last two.
    let next = |by: i32| {
        let mut all = app.windows.clone();
        all.sort_unstable();
        match all.iter().position(|w| *w == front) {
            Some(at) if all.len() > 1 => Act::Switch(all[(at as i32 + by).rem_euclid(all.len() as i32) as usize]),
            Some(_) => Act::Nothing,
            None => app.windows.first().map_or(Act::Nothing, |w| Act::Switch(*w)),
        }
    };
    match press {
        Press::Another => Act::Start,
        Press::Middle => match middle {
            "close" if !app.windows.is_empty() => Act::Close(app.windows.clone()),
            "another" => Act::Start,
            _ => Act::Nothing,
        },
        Press::Wheel(0) => Act::Nothing,
        Press::Wheel(n) => next(-n.signum()),
        Press::Left => match (app.windows.as_slice(), app.active) {
            ([], _) => Act::Start,
            ([one], true) if !minimised(*one) => Act::Minimise(*one),
            ([one], _) => Act::Switch(*one),
            (_, _) if click == "choose" => Act::Choose,
            (_, true) if click == "cycle" => next(1),
            (_, true) => Act::Minimise(front),
            ([last, ..], false) => Act::Switch(*last),
        },
    }
}

/// One line of the right-click menu. An empty text is a dividing line.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub act: Act,
}

pub fn menu(app: &App, title: &dyn Fn(isize) -> String) -> Vec<Line> {
    const MOST: usize = 12;
    let line = |text: &str, act| Line { text: text.into(), act };
    let gap = || line("", Act::Nothing);
    let mut all: Vec<Line> = app.windows.iter().take(MOST).map(|w| Line { text: short(&title(*w)), act: Act::Switch(*w) }).collect();
    if !all.is_empty() {
        all.push(gap());
    }
    all.push(line(if app.windows.is_empty() { "Open" } else { "Open another" }, Act::Start));
    all.push(if app.pinned { line("Unpin from the dock", Act::Unpin) } else { line("Keep on the dock", Act::Pin) });
    if !app.windows.is_empty() {
        all.push(gap());
        all.push(line(if app.windows.len() > 1 { "Close all windows" } else { "Close window" }, Act::Close(app.windows.clone())));
    }
    all
}

/// A title for a menu: not too long, and with "&" doubled, which would underline a letter.
fn short(title: &str) -> String {
    const MOST: usize = 60;
    let cut: String = title.chars().filter(|c| !c.is_control()).take(MOST).collect();
    let more = if title.chars().count() > MOST { "..." } else { "" };
    let text = format!("{}{more}", cut.trim()).replace('&', "&&");
    if text.is_empty() {
        "Window".into()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: isize, app: &str) -> Window {
        Window { id, app: app.into(), path: format!(r"C:\Apps\{app}.exe"), title: format!("{app} {id}"), ..Window::default() }
    }

    fn pin(id: &str) -> Pin {
        Pin { id: id.into(), name: id.to_uppercase(), ..Pin::default() }
    }

    fn ids(apps: &[App]) -> Vec<&str> {
        apps.iter().map(|a| a.id.as_str()).collect()
    }

    #[test]
    fn pins_first_and_nothing_moves_when_another_window_comes_to_the_front() {
        let mut order = Vec::new();
        let pins = [pin("mail"), pin("web")];
        let apps = merge(&pins, &[win(3, "notes"), win(2, "WEB"), win(1, "chat")], 2, &[1], &mut order, false);
        assert_eq!(ids(&apps), ["mail", "web", "notes", "chat"]);
        assert!(apps[1].active && apps[1].pinned && apps[1].windows == [2] && !apps[0].active);
        assert!(apps[3].attention && !apps[2].attention);
        let apps = merge(&pins, &[win(1, "chat"), win(4, "chat"), win(3, "notes"), win(2, "web")], 1, &[], &mut order, false);
        assert_eq!(ids(&apps), ["mail", "web", "notes", "chat"]);
        assert_eq!(apps[3].windows, [1, 4]);
        // One that ends loses its place.
        merge(&pins, &[win(1, "chat")], 1, &[], &mut order, false);
        let apps = merge(&pins, &[win(5, "notes"), win(1, "chat")], 1, &[], &mut order, false);
        assert_eq!(ids(&apps), ["mail", "web", "chat", "notes"]);
    }

    #[test]
    fn other_desktops_count_only_when_asked() {
        let away = Window { elsewhere: true, ..win(1, "chat") };
        assert!(merge(&[], &[away.clone()], 0, &[], &mut Vec::new(), false).is_empty());
        assert_eq!(merge(&[], &[away], 0, &[], &mut Vec::new(), true).len(), 1);
    }

    fn app(windows: &[isize], active: bool) -> App {
        App { id: "a".into(), windows: windows.into(), active, ..App::default() }
    }

    fn press(a: &App, p: Press, front: isize, click: &str) -> Act {
        act(a, p, front, &|w| w == 99, click, "another")
    }

    #[test]
    fn a_click_does_what_a_taskbar_does() {
        assert_eq!(press(&app(&[], false), Press::Left, 0, "switch"), Act::Start);
        assert_eq!(press(&app(&[1], false), Press::Left, 5, "switch"), Act::Switch(1));
        assert_eq!(press(&app(&[1], true), Press::Left, 1, "switch"), Act::Minimise(1));
        // In front but minimised, as after Win+D.
        assert_eq!(press(&app(&[99], true), Press::Left, 99, "switch"), Act::Switch(99));
        assert_eq!(press(&app(&[1, 2], false), Press::Left, 5, "switch"), Act::Switch(1));
        assert_eq!(press(&app(&[1, 2], true), Press::Left, 1, "switch"), Act::Minimise(1));
        assert_eq!(press(&app(&[1, 2], true), Press::Left, 1, "choose"), Act::Choose);
        assert_eq!(press(&app(&[1], false), Press::Another, 5, "switch"), Act::Start);
    }

    #[test]
    fn going_round_reaches_every_window() {
        let mut front = 1;
        let mut seen = vec![];
        for _ in 0..3 {
            // The one in front is always first, as Windows would list it.
            let mut order = vec![1, 2, 3];
            order.sort_by_key(|w| *w != front);
            let Act::Switch(w) = press(&app(&order, true), Press::Left, front, "cycle") else { panic!() };
            seen.push(w);
            front = w;
        }
        assert_eq!(seen, [2, 3, 1]);
        assert_eq!(press(&app(&[1, 2, 3], true), Press::Wheel(1), 1, "switch"), Act::Switch(3));
        assert_eq!(press(&app(&[1], true), Press::Wheel(1), 1, "switch"), Act::Nothing);
        assert_eq!(press(&app(&[], false), Press::Wheel(-2), 1, "switch"), Act::Nothing);
    }

    #[test]
    fn middle_click_is_the_users_choice() {
        let a = app(&[1, 2], true);
        let middle = |m| act(&a, Press::Middle, 1, &|_| false, "switch", m);
        assert_eq!((middle("another"), middle("nothing"), middle("close")), (Act::Start, Act::Nothing, Act::Close(vec![1, 2])));
    }

    #[test]
    fn the_menu_fits_the_app() {
        let title = |w: isize| if w == 1 { "Tom & Jerry".to_string() } else { "x".repeat(200) };
        let all = menu(&App { pinned: true, ..app(&[1, 2], true) }, &title);
        assert_eq!(all[0].text, "Tom && Jerry");
        assert_eq!(all[1].text.len(), 63);
        assert_eq!(all.iter().map(|l| l.act.clone()).skip(3).collect::<Vec<_>>(), [Act::Start, Act::Unpin, Act::Nothing, Act::Close(vec![1, 2])]);
        let all = menu(&app(&[], false), &title);
        assert_eq!(all.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Open", "Keep on the dock"]);
    }

    #[test]
    fn names_from_paths() {
        assert_eq!((stem(r"C:\a.b\my.app.exe").as_str(), stem("plain").as_str()), ("my.app", "plain"));
    }
}
