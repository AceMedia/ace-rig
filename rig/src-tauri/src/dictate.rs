//! A voice typing button over the apps of your choice.
//!
//! Ace Rig cannot add a control to another program's own window. So the button is a small
//! window of Ace Rig's own that sits at a corner of the chosen app's window while that app is
//! in front, and follows it. Pressing it never takes the keyboard from the app: it presses
//! Win+H, the shortcut for voice typing in Windows, for whatever has the text caret.
//!
//! It is off until it is turned on and an app is chosen, and until then nothing of it runs.
//! What is decided here (which window gets the button, where it sits, when it hides) asks
//! Windows nothing, so it is tested without a window. The Windows half is
//! `windows_tools_voice.rs`.

use crate::windows_tools::Rect;
use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, WebviewWindow};

/// What the button presses.
pub const SHORTCUT: &str = "Win+H";
/// Its width and height in pixels at 100% scaling.
pub const SIZE: u32 = 36;
/// The furthest it can be set from its corner, each way.
pub const FAR: u32 = 2000;
pub const MOST: usize = 24;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

/// How the button is drawn: on a disc in the accent colour, or as a bare microphone that sits
/// among an app's own icons, light for a dark app and dark for a light one.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    #[default]
    Disc,
    Light,
    Dark,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct App {
    /// Process name as Windows shows it, with or without `.exe`.
    pub process: String,
    pub on: bool,
    pub corner: Corner,
    /// How far in from the corner, across and up or down, in pixels at 100% scaling.
    pub x: u32,
    pub y: u32,
    pub look: Look,
}

impl Default for App {
    fn default() -> Self {
        // Clear of the box most chat apps have along the bottom.
        App { process: String::new(), on: true, corner: Corner::default(), x: 16, y: 80, look: Look::default() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Dictate {
    pub on: bool,
    pub apps: Vec<App>,
}

/// A program's name as it is compared: no folder, no `.exe`, no capitals.
fn plain(program: &str) -> String {
    let name = program.rsplit(['\\', '/']).next().unwrap_or("").trim().to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

impl Dictate {
    /// Whether anything has to run at all: it is on and an app is chosen.
    pub fn runs(&self) -> bool {
        self.on && self.apps.iter().any(|a| a.on)
    }

    /// The choice for a program, given by its name or its whole path. None when it is not
    /// chosen, is switched off, or the button as a whole is off.
    pub fn chosen(&self, program: &str) -> Option<&App> {
        let name = plain(program);
        self.apps.iter().find(|a| plain(&a.process) == name).filter(|a| self.on && a.on && !name.is_empty())
    }
}

/// What is kept of a list of apps: at most `MOST`, each program once, by name alone. One that
/// cannot be kept is an error when `strict`, and otherwise it is dropped.
pub fn tidy(mut d: Dictate, strict: bool) -> Result<Dictate, String> {
    if strict && d.apps.len() > MOST {
        return Err(format!("The voice typing button keeps {MOST} apps at most."));
    }
    let mut out: Vec<App> = Vec::new();
    for mut a in std::mem::take(&mut d.apps).into_iter().take(MOST) {
        a.process = a.process.trim().to_string();
        (a.x, a.y) = (a.x.min(FAR), a.y.min(FAR));
        let named = !plain(&a.process).is_empty() && a.process.chars().count() <= 80 && !a.process.contains(['\\', '/', ':', '"', '\0', '\r', '\n']);
        let twice = out.iter().any(|o| plain(&o.process) == plain(&a.process));
        match (named, twice) {
            (true, false) => out.push(a),
            (false, _) if strict => return Err("Name the program as Task Manager shows it, such as Discord.exe, without its folder.".into()),
            (_, true) if strict => return Err(format!("{} is in the list twice.", a.process)),
            _ => {}
        }
    }
    d.apps = out;
    Ok(d)
}

/// For the settings file: a list that is wrong in part keeps the rest.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Dictate, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let apps = v["apps"].as_array().map(|a| a.iter().filter_map(|x| serde_json::from_value(x.clone()).ok()).collect()).unwrap_or_default();
    Ok(tidy(Dictate { on: v["on"].as_bool().unwrap_or(false), apps }, false).unwrap_or_default())
}

/// Why the button is not shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// No app window is in front, or it is minimised or hidden.
    NoWindow,
    NotChosen,
    /// A game or a presentation has the whole screen.
    FullScreen,
    /// The window has no room for a button.
    Small,
    /// Something lies over the place the button would have.
    Covered,
}

/// A window that lies above the app's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Above {
    pub rect: Rect,
    /// Drawn through, as the sheets are that some programs lay over the whole screen.
    pub layered: bool,
}

/// Where the button sits: in a corner of the part of the window that is on its screen. A
/// maximised window reaches a little past the screen's edges. None when there is no room.
pub fn spot(frame: Rect, screen: Rect, app: &App, scale: f32) -> Option<Rect> {
    let px = |v: u32| (v as f32 * scale).round() as i32;
    let size = px(SIZE).max(1);
    let f = (frame.0.max(screen.0), frame.1.max(screen.1), frame.2.min(screen.2), frame.3.min(screen.3));
    if f.2 - f.0 < size * 3 || f.3 - f.1 < size * 3 {
        return None;
    }
    let left = if matches!(app.corner, Corner::TopLeft | Corner::BottomLeft) { f.0 + px(app.x) } else { f.2 - size - px(app.x) };
    let top = if matches!(app.corner, Corner::TopLeft | Corner::TopRight) { f.1 + px(app.y) } else { f.3 - size - px(app.y) };
    // Set further in than the window is wide, it stops at the far side.
    let (left, top) = (left.clamp(f.0, f.2 - size), top.clamp(f.1, f.3 - size));
    Some((left, top, left + size, top + size))
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

fn holds(outer: Rect, inner: Rect) -> bool {
    outer.0 <= inner.0 && outer.1 <= inner.1 && outer.2 >= inner.2 && outer.3 >= inner.3
}

/// Whether one of the windows above the app's hides the button's place. A see-through sheet
/// over the whole window does not count: it hides nothing, and with it the button would never
/// show.
pub fn covered(at: Rect, frame: Rect, above: &[Above]) -> bool {
    above.iter().any(|a| overlap(a.rect, at) && !(a.layered && holds(a.rect, frame)))
}

/// Where the button goes for a chosen app whose window is in front, or why it is hidden.
pub fn place(app: &App, frame: Rect, screen: Rect, scale: f32, full_screen: bool, above: &[Above]) -> Result<Rect, Why> {
    if full_screen {
        return Err(Why::FullScreen);
    }
    let at = spot(frame, screen, app, scale).ok_or(Why::Small)?;
    if covered(at, frame, above) {
        return Err(Why::Covered);
    }
    Ok(at)
}

fn saved(app: &AppHandle) -> Dictate {
    app.state::<AppState>().settings.lock().unwrap().dictate.clone()
}

/// Shows the button if it was left on. Called once.
pub fn start(app: &AppHandle) {
    crate::windows_tools::voice_apply(saved(app));
}

/// Takes the button away. Safe to call more than once.
pub fn stop() {
    crate::windows_tools::voice_apply(Dictate::default());
}

#[tauri::command]
pub fn dictate_state(app: AppHandle) -> Dictate {
    saved(&app)
}

/// The whole choice, from the main window and from nowhere else.
#[tauri::command(async)]
pub fn dictate_set(app: AppHandle, window: WebviewWindow, dictate: Dictate) -> Result<Dictate, String> {
    crate::only_main(&window)?;
    let new = tidy(dictate, true)?;
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = std::mem::replace(&mut s.dictate, new.clone());
        if let Err(e) = crate::store_settings(&s) {
            s.dictate = before;
            return Err(e);
        }
    }
    crate::windows_tools::voice_apply(new.clone());
    Ok(new)
}

/// The programs with a window open now, to choose from.
#[tauri::command(async)]
pub fn dictate_programs(window: WebviewWindow) -> Result<Vec<String>, String> {
    crate::only_main(&window)?;
    Ok(crate::windows_tools::voice_programs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(process: &str) -> App {
        App { process: process.into(), ..App::default() }
    }

    fn with(apps: Vec<App>) -> Dictate {
        Dictate { on: true, apps }
    }

    #[test]
    fn it_is_off_and_empty_until_set_up() {
        let d = Dictate::default();
        assert!(!d.on && d.apps.is_empty() && !d.runs());
        // On with nothing chosen, or chosen but off, still runs nothing.
        assert!(!Dictate { on: true, apps: Vec::new() }.runs());
        assert!(!Dictate { on: false, apps: vec![app("Discord.exe")] }.runs());
        assert!(!with(vec![App { on: false, ..app("Discord.exe") }]).runs());
        assert!(with(vec![App { on: false, ..app("a") }, app("Discord.exe")]).runs());
    }

    #[test]
    fn only_a_chosen_app_that_is_switched_on_gets_the_button() {
        let d = with(vec![app("Discord.exe"), App { on: false, ..app("notepad") }, app("Code")]);
        // By name or by whole path, with or without .exe, whatever the capitals.
        for program in ["discord.exe", "Discord", r"c:\users\x\appdata\local\discord\app-1.0\discord.exe", "DISCORD.EXE"] {
            assert_eq!(d.chosen(program).map(|a| a.process.as_str()), Some("Discord.exe"), "{program}");
        }
        assert_eq!(d.chosen(r"C:\Programs\Code.exe").map(|a| a.process.as_str()), Some("Code"));
        for program in ["notepad.exe", "discordptb.exe", "explorer.exe", "", ".exe", r"c:\discord.exe\other.exe"] {
            assert_eq!(d.chosen(program), None, "{program}");
        }
        assert_eq!(Dictate { on: false, ..d }.chosen("discord.exe"), None, "off as a whole");
    }

    #[test]
    fn keeps_only_apps_that_are_whole() {
        let all = vec![app("  Discord.exe "), app("discord"), app(""), app(".exe"), app(r"C:\x\slack.exe"), app(&"n".repeat(81)), App { x: 99_999, y: 5, corner: Corner::TopLeft, ..app("Slack.exe") }];
        let kept = tidy(with(all.clone()), false).unwrap();
        assert_eq!(kept.apps.iter().map(|a| a.process.as_str()).collect::<Vec<_>>(), ["Discord.exe", "Slack.exe"]);
        assert_eq!((kept.apps[1].x, kept.apps[1].y, kept.apps[1].corner, kept.on), (FAR, 5, Corner::TopLeft, true));
        // From the page where they are chosen, what is wrong is said and nothing is kept.
        assert!(tidy(with(all), true).is_err());
        assert_eq!(tidy(with(vec![app("Discord.exe"), app("DISCORD")]), true).unwrap_err(), "DISCORD is in the list twice.");
        assert!(tidy(with(vec![app(r"C:\x\slack.exe")]), true).unwrap_err().contains("Task Manager"));
        let many: Vec<App> = (0..30).map(|i| app(&format!("app{i}"))).collect();
        assert_eq!(tidy(with(many.clone()), false).unwrap().apps.len(), MOST);
        assert!(tidy(with(many), true).is_err());
    }

    #[test]
    fn a_settings_file_that_is_wrong_in_part_keeps_the_rest() {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct S {
            #[serde(deserialize_with = "lenient")]
            dictate: Dictate,
        }
        let s: S = serde_json::from_str(r#"{ "dictate": { "on": true, "apps": [{ "process": "Discord.exe", "corner": "top_right", "x": 4, "look": "light" }, 7, { "process": "a", "corner": "middle" }, { "process": "b", "look": "neon" }, { "process": "Slack" }] } }"#).unwrap();
        assert!(s.dictate.on);
        assert_eq!(s.dictate.apps, vec![App { corner: Corner::TopRight, x: 4, look: Look::Light, ..app("Discord.exe") }, app("Slack")]);
        for text in [r#"{ "dictate": "yes" }"#, r#"{ "dictate": { "on": "yes", "apps": 3 } }"#, "{}"] {
            let s: S = serde_json::from_str(text).unwrap();
            assert_eq!(s.dictate, Dictate::default(), "{text}");
        }
        // And the whole of the settings takes it as it is written.
        let mut all = crate::Settings::default();
        assert_eq!(all.dictate, Dictate::default(), "off in new settings");
        all.dictate = with(vec![App { corner: Corner::BottomLeft, x: 1, y: 2, look: Look::Light, ..app("Discord.exe") }]);
        let back: crate::Settings = serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap();
        assert_eq!(back.dictate, all.dictate);
    }

    #[test]
    fn it_sits_in_its_corner_of_the_window() {
        let (frame, screen) = ((100, 50, 1100, 850), (0, 0, 1920, 1080));
        let at = |corner, x, y, scale| spot(frame, screen, &App { corner, x, y, ..App::default() }, scale);
        assert_eq!(at(Corner::BottomRight, 16, 80, 1.0), Some((1048, 734, 1084, 770)));
        assert_eq!(at(Corner::TopLeft, 16, 80, 1.0), Some((116, 130, 152, 166)));
        assert_eq!(at(Corner::TopRight, 0, 0, 1.0), Some((1064, 50, 1100, 86)));
        assert_eq!(at(Corner::BottomLeft, 0, 0, 1.0), Some((100, 814, 136, 850)));
        // On a screen at 150% the button and its distances grow with everything else.
        assert_eq!(at(Corner::BottomRight, 16, 80, 1.5), Some((1022, 676, 1076, 730)));
        // Set further in than the window is wide, it stops at the far side, still inside.
        assert_eq!(at(Corner::BottomRight, FAR, FAR, 1.0), Some((100, 50, 136, 86)));
        assert_eq!(at(Corner::TopLeft, FAR, FAR, 1.0), Some((1064, 814, 1100, 850)));
    }

    #[test]
    fn it_stays_on_the_screen_and_needs_room() {
        let screen = (0, 0, 1920, 1080);
        let corner = App { x: 0, y: 0, ..App::default() };
        // A maximised window reaches past the screen's edges.
        assert_eq!(spot((-8, -8, 1928, 1048), screen, &corner, 1.0), Some((1884, 1012, 1920, 1048)));
        // One that hangs off the right keeps the button on the part that is seen.
        assert_eq!(spot((1500, 100, 2400, 700), screen, &corner, 1.0), Some((1884, 664, 1920, 700)));
        // No room in a window under three buttons wide or high, or one that is mostly off the screen.
        assert_eq!(spot((0, 0, 107, 600), screen, &corner, 1.0), None);
        assert_eq!(spot((0, 0, 600, 107), screen, &corner, 1.0), None);
        assert_eq!(spot((1850, 100, 2600, 700), screen, &corner, 1.0), None);
        assert!(spot((0, 0, 108, 108), screen, &corner, 1.0).is_some());
    }

    #[test]
    fn it_hides_when_something_lies_over_it() {
        let frame = (100, 50, 1100, 850);
        let at = (1048, 734, 1084, 770);
        let solid = |rect| Above { rect, layered: false };
        assert!(!covered(at, frame, &[]));
        assert!(covered(at, frame, &[solid((1000, 700, 1300, 900))]), "a window over the corner");
        assert!(covered(at, frame, &[solid((0, 0, 50, 50)), solid((1083, 769, 1200, 800))]), "by one pixel");
        assert!(!covered(at, frame, &[solid((1084, 734, 1200, 770)), solid((0, 0, 1048, 1080)), solid((100, 50, 1100, 734))]), "next to it is not over it");
        assert!(covered(at, frame, &[solid((0, 0, 1920, 1080))]), "a real window over everything");
        // A see-through sheet over the whole window hides nothing. A small one is a real thing
        // such as a menu.
        assert!(!covered(at, frame, &[Above { rect: (0, 0, 1920, 1080), layered: true }]));
        assert!(covered(at, frame, &[Above { rect: (1000, 700, 1300, 900), layered: true }]));
    }

    #[test]
    fn it_hides_for_a_full_screen_game_a_small_window_and_a_cover() {
        let (frame, screen, a) = ((100, 50, 1100, 850), (0, 0, 1920, 1080), App::default());
        assert_eq!(place(&a, frame, screen, 1.0, false, &[]), Ok((1048, 734, 1084, 770)));
        assert_eq!(place(&a, screen, screen, 1.0, true, &[]), Err(Why::FullScreen));
        assert_eq!(place(&a, (100, 50, 180, 850), screen, 1.0, false, &[]), Err(Why::Small));
        assert_eq!(place(&a, frame, screen, 1.0, false, &[Above { rect: (1000, 700, 1300, 900), layered: false }]), Err(Why::Covered));
    }

    #[test]
    fn it_presses_the_voice_typing_shortcut_and_only_the_main_window_sets_it() {
        assert_eq!(crate::deck::shortcut(SHORTCUT).unwrap(), [0x5B, b'H' as u16]);
        let text = include_str!("dictate.rs");
        let set = text.split_once("pub fn dictate_set(").unwrap().1;
        assert!(set[..set.find("tidy(").unwrap()].contains("crate::only_main(&window)?;"));
        let programs = text.split_once("pub fn dictate_programs(").unwrap().1;
        assert!(programs[..programs.find("voice_programs").unwrap()].contains("crate::only_main(&window)?;"));
    }
}
