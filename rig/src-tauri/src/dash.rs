//! The dashboard: a page of Ace Rig's own that fills one chosen screen, for a spare monitor.
//! Off until the user turns it on and picks the screen.
//!
//! It is an ordinary window, with three things of its own:
//! - It never takes the keyboard, so a click or a touch on it leaves a game its keys.
//! - It lies below the other windows, like a desktop. Nothing can be lost behind it.
//! - It is on the chosen screen or nowhere. While that screen is away the window is closed, and
//!   it comes back with the screen. It never moves to another one.

use crate::monitors::{self, Place};
use crate::taskbar::Rect;
use crate::{data_dir, game, AppState};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewWindow};

/// The window's label. Its page may press the keys the tray menu has: `quick::from_our_controls`.
pub const LABEL: &str = "dash";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Dash {
    pub on: bool,
    /// The screen's lasting id, as `monitors::places` gives it. Windows' own numbers change.
    pub screen: String,
}

static UP: AtomicBool = AtomicBool::new(false);

/// The dashboard is on a screen now, so somebody may be reading it.
pub fn up() -> bool {
    UP.load(Ordering::Relaxed)
}

/// The smallest room worth a page.
const LEAST: (i32, i32) = (320, 160);

/// Where the window goes, if anywhere: the chosen screen without its taskbar.
fn room(d: &Dash, places: &[Place]) -> Option<Rect> {
    if !d.on {
        return None;
    }
    let p = places.iter().find(|p| p.id == d.screen)?;
    let (s, mut r) = (p.rect, p.work);
    // A window over the whole screen counts as a full-screen app, for Windows and for Ace Rig's
    // own dock and taskbar. One row of pixels less, and it is a window like any other.
    if r.0 <= s.0 && r.1 <= s.1 && r.2 >= s.2 && r.3 >= s.3 {
        r.3 = s.3 - 1;
    }
    (r.2 - r.0 >= LEAST.0 && r.3 - r.1 >= LEAST.1).then_some(r)
}

/// What the page in the main window shows.
#[derive(Serialize)]
pub struct State {
    on: bool,
    screen: String,
    screens: Vec<Place>,
    /// Why it is on and not to be seen.
    note: Option<String>,
}

fn saved(app: &AppHandle) -> Dash {
    app.state::<AppState>().settings.lock().unwrap().dashboard.clone()
}

fn state(app: &AppHandle) -> State {
    let (d, screens) = (saved(app), monitors::places());
    let note = match (d.on, screens.iter().find(|p| p.id == d.screen)) {
        (true, None) => Some("That screen is not connected now. The dashboard comes back when it is.".to_string()),
        (true, Some(_)) if room(&d, &screens).is_none() => Some("That screen has too little room for it.".to_string()),
        _ => None,
    };
    State { on: d.on, screen: d.screen, screens, note }
}

#[tauri::command(async)]
pub fn dash_state(app: AppHandle) -> State {
    state(&app)
}

/// Turns it on or off, or moves it. Only a screen that is there now can be chosen.
#[tauri::command(async)]
pub fn dash_set(app: AppHandle, window: WebviewWindow, on: bool, screen: String) -> Result<State, String> {
    crate::only_main(&window)?;
    if on && !monitors::places().iter().any(|p| p.id == screen) {
        return Err("That screen is not connected.".into());
    }
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = s.dashboard.clone();
        s.dashboard = Dash { on, screen };
        if let Err(e) = crate::store_settings(&s) {
            s.dashboard = before;
            return Err(e);
        }
    }
    sync(&app);
    Ok(state(&app))
}

fn note(what: &str) {
    // The same trouble every two seconds is said once.
    static LAST: Mutex<String> = Mutex::new(String::new());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if *last != what {
        *last = what.to_string();
        game::log(&data_dir(), &format!("dashboard: {what}"));
    }
}

fn open(app: &AppHandle) -> Result<WebviewWindow, String> {
    tauri::WebviewWindowBuilder::new(app, LABEL, tauri::WebviewUrl::App("dash.html".into()))
        .title("Ace Rig dashboard")
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())
}

/// Makes the window match the setting and the screens that are there. Never on the thread that
/// runs the windows: making one from there would wait for itself.
fn sync(app: &AppHandle) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let d = saved(app);
    let want = if d.on { room(&d, &monitors::places()) } else { None };
    match (want, app.get_webview_window(LABEL)) {
        (None, Some(w)) => {
            let _ = w.destroy();
            note(if d.on { "its screen is away, closed" } else { "off" });
        }
        (None, None) => {}
        (Some(r), Some(w)) => os::place(&w, r, false),
        (Some(r), None) => match open(app) {
            Ok(w) => {
                os::place(&w, r, true);
                // Coming onto a screen with another scaling, Windows may have resized it.
                os::place(&w, r, false);
                note(&format!("on, at {r:?}"));
            }
            Err(e) => note(&format!("the window could not be made: {e}")),
        },
    }
    UP.store(want.is_some(), Ordering::Relaxed);
}

/// The screen a start argument means, if it is there.
fn asked(word: &str, places: &[Place]) -> Option<String> {
    let found = match word {
        "spare" => places.iter().find(|p| !p.main),
        "main" => places.iter().find(|p| p.main),
        n => places.get(n.parse::<usize>().ok()?.checked_sub(1)?),
    };
    found.map(|p| p.id.clone())
}

/// Brings a saved dashboard back a moment after the start, and then follows the screens: one
/// that is unplugged, plugged in again or resized.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    // `--dash spare`, `--dash main` or `--dash 2` shows it for this run without saving it, for
    // testing: the first screen that is not the main one, the main one, or the second in
    // Windows' order.
    let test = std::env::args().skip_while(|a| a != "--dash").nth(1);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        if let Some(screen) = test.and_then(|t| asked(&t, &monitors::places())) {
            app.state::<AppState>().settings.lock().unwrap().dashboard = Dash { on: true, screen };
        }
        loop {
            // While it is off and closed there is nothing to ask Windows.
            if saved(&app).on || app.get_webview_window(LABEL).is_some() {
                sync(&app);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

#[cfg(windows)]
mod os {
    use super::Rect;
    use tauri::WebviewWindow;
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };

    /// Puts the window in its room and shows it, without giving it the keyboard. `first` also
    /// makes it a window that never takes it, and lays it below the others.
    pub fn place(w: &WebviewWindow, r: Rect, first: bool) {
        let Ok(h) = w.hwnd() else { return };
        let h = h.0 as HWND;
        unsafe {
            if first {
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
            }
            let mut now = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(h, &mut now);
            if first || (now.left, now.top, now.right, now.bottom) != r {
                SetWindowPos(h, HWND_BOTTOM, r.0, r.1, r.2 - r.0, r.3 - r.1, SWP_NOACTIVATE | if first { 0 } else { SWP_NOZORDER });
            }
            if IsWindowVisible(h) == 0 {
                ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn place(_w: &tauri::WebviewWindow, _r: super::Rect, _first: bool) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(id: &str, rect: Rect, work: Rect) -> Place {
        Place { id: id.into(), name: "Screen".into(), rect, work, main: false }
    }

    fn on(screen: &str) -> Dash {
        Dash { on: true, screen: screen.into() }
    }

    #[test]
    fn it_is_on_its_own_screen_or_nowhere() {
        let main = place("a", (0, 0, 2560, 1440), (0, 0, 2560, 1392));
        let spare = place("b", (2560, 0, 4480, 720), (2560, 0, 4480, 672));
        let both = [main.clone(), spare.clone()];
        assert_eq!(room(&on("b"), &both), Some((2560, 0, 4480, 672)));
        // Unplugged: not on the main screen instead.
        assert_eq!(room(&on("b"), &[main]), None);
        assert_eq!(room(&Dash { on: false, screen: "b".into() }, &both), None);
        assert_eq!(room(&on(""), &both), None);
    }

    #[test]
    fn it_never_counts_as_a_full_screen_app() {
        // No taskbar on that screen: the room would be the whole of it.
        let bare = place("b", (2560, 0, 4480, 720), (2560, 0, 4480, 720));
        let r = room(&on("b"), &[bare.clone()]).unwrap();
        assert_eq!(r, (2560, 0, 4480, 719));
        assert!(!crate::dock::show::full_screen(&[crate::dock::show::Over { rect: r, full: r == bare.rect }], bare.rect));
        // A taskbar that hides gives its strip back, and the page with it.
        let hidden = place("b", (0, 0, 1920, 720), (-1, -1, 1921, 721));
        assert_eq!(room(&on("b"), &[hidden]), Some((-1, -1, 1921, 719)));
    }

    #[test]
    fn a_start_argument_names_a_screen_that_is_there() {
        let mut main = place("a", (0, 0, 2560, 1440), (0, 0, 2560, 1392));
        main.main = true;
        let both = [main.clone(), place("b", (2560, 0, 4480, 720), (2560, 0, 4480, 672))];
        assert_eq!(asked("spare", &both).as_deref(), Some("b"));
        assert_eq!(asked("main", &both).as_deref(), Some("a"));
        assert_eq!(asked("2", &both).as_deref(), Some("b"));
        for none in ["0", "3", "", "left"] {
            assert_eq!(asked(none, &both), None, "{none}");
        }
        assert_eq!(asked("spare", &[main]), None);
    }

    #[test]
    fn a_sliver_of_a_screen_gets_none() {
        let thin = place("b", (0, 0, 300, 2000), (0, 0, 300, 2000));
        assert_eq!(room(&on("b"), &[thin]), None);
    }

    #[test]
    fn a_settings_file_without_it_reads_as_off() {
        let s: crate::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.dashboard, Dash::default());
        assert!(!s.dashboard.on);
    }
}
