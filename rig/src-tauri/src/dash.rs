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
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

/// The window's label. Its page may press the keys the tray menu has: `quick::from_our_controls`.
pub const LABEL: &str = "dash";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Dash {
    pub on: bool,
    /// The screen's lasting id, as `monitors::places` gives it. Windows' own numbers change.
    pub screen: String,
    /// What is on it. One page shows at a time.
    pub pages: Vec<Page>,
}

impl Default for Dash {
    fn default() -> Self {
        Dash { on: false, screen: String::new(), pages: vec![Page::first()] }
    }
}

/// A grid of so many columns and rows over the whole screen, and the tiles on it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Page {
    pub name: String,
    pub columns: u32,
    pub rows: u32,
    pub tiles: Vec<Tile>,
}

impl Default for Page {
    fn default() -> Self {
        Page { name: String::new(), columns: 16, rows: 6, tiles: Vec::new() }
    }
}

/// One thing on a page. `x` and `y` count cells from the top left; `w` and `h` are in cells.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Tile {
    pub id: String,
    /// One of `KINDS`. The page draws it; `ui/dashkinds.js` says what each is and offers.
    pub kind: String,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// The kind's own choices: short words, numbers and switches only.
    pub options: serde_json::Map<String, serde_json::Value>,
}

/// What a tile can be. A kind that is not here is dropped when a layout is read, so a layout
/// from a newer version loses those tiles and nothing else.
pub const KINDS: [&str; 20] = ["clock", "chart", "power", "mode", "brightness", "keys", "host", "media", "volume", "mixer", "deck", "weather", "calendar", "timer", "note", "assist", "term", "key", "obs", "micmix"];
const METRICS: [&str; 5] = ["cpu", "mem", "gpu", "disk", "net"];
const MOST_PAGES: usize = 8;
const MOST_TILES: usize = 40;

fn tile(id: &str, kind: &str, at: (u32, u32, u32, u32), options: &[(&str, serde_json::Value)]) -> Tile {
    Tile { id: id.into(), kind: kind.into(), x: at.0, y: at.1, w: at.2, h: at.3, options: options.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() }
}

impl Page {
    /// The layout a new dashboard has, made for a wide, low screen: the clock and the keys on
    /// the left, the charts in two rows in the middle, the switches stacked on the right.
    pub fn first() -> Page {
        let chart = |m: &str, at| tile(m, "chart", at, &[("metric", m.into())]);
        let tiles = vec![
            tile("clock", "clock", (0, 0, 3, 4), &[]),
            tile("keys", "keys", (0, 4, 3, 2), &[]),
            chart("cpu", (3, 0, 3, 3)),
            chart("gpu", (6, 0, 3, 3)),
            chart("mem", (3, 3, 2, 3)),
            chart("disk", (5, 3, 2, 3)),
            chart("net", (7, 3, 2, 3)),
            tile("power", "power", (9, 0, 3, 2), &[]),
            tile("mode", "mode", (9, 2, 3, 2), &[]),
            tile("brightness", "brightness", (9, 4, 3, 2), &[]),
        ];
        Page { name: "Home".into(), columns: 12, rows: 6, tiles }
    }

    fn tidy(mut self, number: usize) -> Page {
        self.name = self.name.trim().chars().filter(|c| !c.is_control()).take(24).collect();
        if self.name.is_empty() {
            self.name = format!("Page {number}");
        }
        self.columns = self.columns.clamp(4, 24);
        self.rows = self.rows.clamp(2, 12);
        self.tiles.retain(|t| KINDS.contains(&t.kind.as_str()));
        self.tiles.truncate(MOST_TILES);
        let mut ids: Vec<String> = Vec::new();
        for t in &mut self.tiles {
            t.w = t.w.clamp(1, self.columns);
            t.h = t.h.clamp(1, self.rows);
            t.x = t.x.min(self.columns - t.w);
            t.y = t.y.min(self.rows - t.h);
            t.id = t.id.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-').take(16).collect();
            if t.id.is_empty() || ids.contains(&t.id) {
                t.id = (1..).map(|n| format!("t{n}")).find(|id| !ids.contains(id)).unwrap_or_default();
            }
            ids.push(t.id.clone());
            // Nothing a page could be made to open or run: only short plain values.
            let plain = |v: &serde_json::Value| v.is_boolean() || v.is_number() || v.as_str().is_some_and(|s| s.chars().count() <= 80 && !s.chars().any(char::is_control));
            let kept: Vec<String> = t.options.iter().filter(|(k, v)| k.len() <= 24 && plain(v)).map(|(k, _)| k.clone()).take(8).collect();
            t.options.retain(|k, _| kept.contains(k));
            if t.kind == "chart" && !t.options.get("metric").and_then(|m| m.as_str()).is_some_and(|m| METRICS.contains(&m)) {
                t.options.insert("metric".into(), "cpu".into());
            }
        }
        self
    }
}

impl Dash {
    /// Within the limits, whatever was asked for. No pages at all means the first layout.
    pub fn tidy(mut self) -> Dash {
        self.pages.truncate(MOST_PAGES);
        self.pages = self.pages.into_iter().enumerate().map(|(i, p)| p.tidy(i + 1)).collect();
        if self.pages.is_empty() {
            self.pages.push(Page::first());
        }
        self
    }
}

/// Reads the saved dashboard so that one unreadable page or tile does not lose the rest, and a
/// file from before there were pages gets the first layout.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Dash, D::Error> {
    Ok(read(&serde_json::Value::deserialize(d)?))
}

fn read(v: &serde_json::Value) -> Dash {
    Dash { on: v["on"].as_bool().unwrap_or(false), screen: v["screen"].as_str().unwrap_or_default().into(), pages: pages(&v["pages"]).unwrap_or_else(|| vec![Page::first()]) }.tidy()
}

/// The pages in a list, each read by itself and not yet tidied. None where there is no list.
pub fn pages(v: &serde_json::Value) -> Option<Vec<Page>> {
    let page = |p: &serde_json::Value| {
        let o = p.as_object()?;
        let number = |k: &str, or: u32| o.get(k).and_then(|n| n.as_u64()).map_or(or, |n| n.min(1000) as u32);
        let tiles = o.get("tiles").and_then(|t| t.as_array()).map(|a| a.iter().filter_map(|t| serde_json::from_value::<Tile>(t.clone()).ok()).collect()).unwrap_or_default();
        Some(Page { name: o.get("name").and_then(|n| n.as_str()).unwrap_or_default().into(), columns: number("columns", 16), rows: number("rows", 6), tiles })
    };
    Some(v.as_array()?.iter().filter_map(page).collect())
}

/// How the dashboard looks: its style, and colours of the user's own. An empty colour is the
/// theme's.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Look {
    /// One of `STYLES`.
    pub style: String,
    /// What is lit and drawn in colour.
    pub accent: String,
    /// The ground of a tile.
    pub ground: String,
    /// The line around a tile.
    pub line: String,
    /// The headings of tiles.
    pub label: String,
    /// The numbers that are live.
    pub data: String,
    /// The page behind the tiles.
    pub page: String,
    /// The text.
    pub ink: String,
    /// The dithered shading, where it is not to be the lit colour.
    pub tint: String,
    /// The faces of the keys.
    pub key: String,
    /// What is behind the tiles: one of `BACKS`.
    pub back: String,
    /// The picture for the "picture" background: a file on this PC.
    pub picture: String,
    /// How see-through the tiles are, in percent, so that the background shows. A tile may have
    /// an amount of its own, in its option "glass".
    pub glass: u8,
    /// How much of the page's colour lies over a background that is not the colour, in percent:
    /// a shade that keeps what is on the tiles readable.
    pub veil: u8,
    /// The line round each tile: one of `EDGES`. A tile may have its own, in its option "edge".
    pub edge: String,
    /// Where the dithered look is to draw flat and not dithered: any of `FLATS`.
    pub flat: Vec<String>,
}

/// Round a tile: its line as the look draws it, or no line and no tick on it ("none").
pub const EDGES: [&str; 2] = ["", "none"];
/// What the dithered look dithers, each of which can be flat by itself: the band behind a
/// tile's heading (gone when flat), the fill of a chart, and the empty part of a bar.
pub const FLATS: [&str; 3] = ["band", "charts", "bars"];

/// Behind the tiles: the page's colour, a picture, the scene the live wallpaper shows drawn
/// again on the page, or nothing at all ("clear"), so that the window is see-through to what is
/// behind it on its screen: the wallpaper itself, in step with the other screens.
pub const BACKS: [&str; 4] = ["", "picture", "wallpaper", "clear"];
/// The shade over a background, at most: some of the background always shows.
pub const VEIL_MOST: u8 = 90;
/// A tile may be wholly see-through: its words, charts, keys and edge stay.
pub const GLASS_MOST: u8 = 100;
const PICTURES: [(&str, &str); 6] = [(".png", "image/png"), (".jpg", "image/jpeg"), (".jpeg", "image/jpeg"), (".webp", "image/webp"), (".bmp", "image/bmp"), (".gif", "image/gif")];
const PICTURE_MOST: u64 = 12 * 1024 * 1024;
pub const THEMES_MOST: usize = 12;
const THEME_NAME: usize = 24;

/// What kind of picture a file is by its name, for one the page can show.
pub fn picture_kind(path: &str) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    PICTURES.iter().find(|(ext, _)| lower.ends_with(ext)).map(|p| p.1)
}

/// Bytes as base64, for a picture handed to the page as a data address.
pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let n = (three[0] as u32) << 16 | (*three.get(1).unwrap_or(&0) as u32) << 8 | *three.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= three.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A look saved under a name, to be picked again.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    pub look: Look,
}

/// Themes with names, one of each name, and no more than there is room for.
pub fn tidy_themes(all: Vec<Theme>) -> Vec<Theme> {
    let mut out: Vec<Theme> = Vec::new();
    for t in all {
        let name: String = t.name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(THEME_NAME).collect();
        if !name.is_empty() && out.len() < THEMES_MOST && !out.iter().any(|o| o.name.eq_ignore_ascii_case(&name)) {
            out.push(Theme { name, look: t.look.tidy() });
        }
    }
    out
}

pub fn themes_lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Theme>, D::Error> {
    Ok(tidy_themes(serde_json::from_value::<Vec<Theme>>(serde_json::Value::deserialize(d)?).unwrap_or_default()))
}

/// "dither" has cut corners and dithered shading; "plain" is the look from before there were two.
pub const STYLES: [&str; 2] = ["dither", "plain"];

impl Default for Look {
    fn default() -> Look {
        let none = String::new;
        Look { style: STYLES[0].into(), accent: none(), ground: none(), line: none(), label: none(), data: none(), page: none(), ink: none(), tint: none(), key: none(), back: none(), picture: none(), glass: 0, veil: 0, edge: none(), flat: Vec::new() }
    }
}

impl Look {
    /// A style there is, and colours that are colours and nothing else a page could be handed.
    pub fn tidy(mut self) -> Look {
        if !STYLES.contains(&self.style.as_str()) {
            self.style = STYLES[0].into();
        }
        for c in [&mut self.accent, &mut self.ground, &mut self.line, &mut self.label, &mut self.data, &mut self.page, &mut self.ink, &mut self.tint, &mut self.key] {
            *c = c.to_ascii_lowercase();
            if !(c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|d| d.is_ascii_hexdigit())) {
                c.clear();
            }
        }
        // A path and nothing else: the page never reads it, it only shows it in a text box.
        self.picture = self.picture.trim().chars().take(400).collect();
        if self.picture.chars().any(char::is_control) || picture_kind(&self.picture).is_none() {
            self.picture.clear();
        }
        if !BACKS.contains(&self.back.as_str()) || (self.back == "picture" && self.picture.is_empty()) {
            self.back.clear();
        }
        self.glass = self.glass.min(GLASS_MOST);
        self.veil = self.veil.min(VEIL_MOST);
        if !EDGES.contains(&self.edge.as_str()) {
            self.edge.clear();
        }
        // In the order of `FLATS`, each once, so that two looks that are alike compare alike.
        self.flat = FLATS.iter().filter(|f| self.flat.iter().any(|x| x == *f)).map(|f| f.to_string()).collect();
        self
    }
}

pub fn look_lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Look, D::Error> {
    Ok(serde_json::from_value::<Look>(serde_json::Value::deserialize(d)?).unwrap_or_default().tidy())
}

/// `--dash-back clear` (or another of `BACKS`) shows the dashboard with that behind its tiles
/// for this run, for testing. It is never written to the settings.
fn tried_back() -> Option<&'static str> {
    static TRIED: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    *TRIED.get_or_init(|| {
        let word = std::env::args().skip_while(|a| a != "--dash-back").nth(1)?;
        BACKS.iter().copied().find(|b| *b == word && *b != "picture")
    })
}

/// The look as the dashboard is to show it now.
fn shown(mut look: Look) -> Look {
    if let Some(back) = tried_back() {
        look.back = back.into();
    }
    look
}

#[tauri::command]
pub fn dash_look(app: AppHandle) -> Look {
    shown(app.state::<AppState>().settings.lock().unwrap().dash_look.clone())
}

/// The look, from the Dashboard page or from the dashboard's own menu. Both hear it as the
/// event "dash-look".
#[tauri::command(async)]
pub fn dash_look_set(app: AppHandle, window: WebviewWindow, look: Look) -> Result<Look, String> {
    if window.label() != LABEL {
        crate::only_main(&window)?;
    }
    let mut look = look.tidy();
    {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        // In a run that tries a background, the pages hold the tried one and would hand it back
        // with any other change: what is stored keeps the background it had.
        if tried_back().is_some() {
            look.back = s.dash_look.back.clone();
        }
        let before = std::mem::replace(&mut s.dash_look, look.clone());
        if let Err(e) = crate::store_settings(&s) {
            s.dash_look = before;
            return Err(e);
        }
    }
    let look = shown(look);
    if let Some(w) = app.get_webview_window(LABEL) {
        os::clear(&w, look.back == "clear");
    }
    let _ = app.emit("dash-look", &look);
    Ok(look)
}

/// The picture behind the tiles, as an address the page can show without being let into the
/// disk. Only the file named in the look is read, only if it is a picture and not too big.
#[tauri::command(async)]
pub fn dash_picture(app: AppHandle, window: WebviewWindow) -> Result<Option<String>, String> {
    if window.label() != LABEL {
        crate::only_main(&window)?;
    }
    let path = app.state::<AppState>().settings.lock().unwrap().dash_look.picture.clone();
    let Some(kind) = picture_kind(&path) else { return Ok(None) };
    let size = std::fs::metadata(&path).map_err(|_| format!("{path} is not a file Ace Rig can find."))?.len();
    if size > PICTURE_MOST {
        return Err(format!("{path} is too big for a background: 12 MB at most."));
    }
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    Ok(Some(format!("data:{kind};base64,{}", base64(&bytes))))
}

#[tauri::command]
pub fn dash_themes(app: AppHandle) -> Vec<Theme> {
    app.state::<AppState>().settings.lock().unwrap().dash_themes.clone()
}

/// Keeps the look as it is now under `name`, or with `remove` takes that theme away. Both
/// windows hear the themes as the event "dash-themes".
#[tauri::command(async)]
pub fn dash_theme_set(app: AppHandle, window: WebviewWindow, name: String, remove: bool) -> Result<Vec<Theme>, String> {
    if window.label() != LABEL {
        crate::only_main(&window)?;
    }
    let themes = {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = s.dash_themes.clone();
        let mut all: Vec<Theme> = before.iter().filter(|t| !t.name.eq_ignore_ascii_case(name.trim())).cloned().collect();
        if !remove {
            if all.len() >= THEMES_MOST {
                return Err(format!("There is room for {THEMES_MOST} themes. Remove one first."));
            }
            all.insert(0, Theme { name: name.clone(), look: s.dash_look.clone() });
            all = tidy_themes(all);
            if !all.iter().any(|t| t.name.eq_ignore_ascii_case(name.trim())) && all.len() == before.len() {
                return Err("A theme needs a name.".into());
            }
        }
        s.dash_themes = all.clone();
        if let Err(e) = crate::store_settings(&s) {
            s.dash_themes = before;
            return Err(e);
        }
        all
    };
    let _ = app.emit("dash-themes", &themes);
    Ok(themes)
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
    // Never past the screen: a taskbar that hides reports a work area a little larger. Where no
    // taskbar is, this is the whole screen, and `is` keeps it from counting as a full-screen app.
    let (s, w) = (p.rect, p.work);
    let r = (w.0.max(s.0), w.1.max(s.1), w.2.min(s.2), w.3.min(s.3));
    (r.2 - r.0 >= LEAST.0 && r.3 - r.1 >= LEAST.1).then_some(r)
}

static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Whether this window is the dashboard. It may cover its whole screen and is still no
/// full-screen app: the taskbar and the dock ask here before they make way for one.
pub fn is(window: isize) -> bool {
    window != 0 && WINDOW.load(Ordering::Relaxed) == window
}

/// What the page in the main window shows.
#[derive(Serialize)]
pub struct State {
    on: bool,
    screen: String,
    screens: Vec<Place>,
    /// Why it is on and not to be seen.
    note: Option<String>,
    pages: Vec<Page>,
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
    State { on: d.on, screen: d.screen, screens, note, pages: d.pages }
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
        s.dashboard = Dash { on, screen, pages: before.pages.clone() };
        if let Err(e) = crate::store_settings(&s) {
            s.dashboard = before;
            return Err(e);
        }
    }
    sync(&app);
    Ok(state(&app))
}

/// The pages, for the dashboard itself. Asks Windows nothing.
#[tauri::command]
pub fn dash_pages(app: AppHandle) -> Vec<Page> {
    saved(&app).pages
}

/// The editor's whole layout. What comes back is what was kept of it; the dashboard hears it
/// as the event "dash" and redraws at once.
#[tauri::command(async)]
pub fn dash_layout(app: AppHandle, window: WebviewWindow, pages: Vec<Page>) -> Result<State, String> {
    // From the Dashboard page, or from the dashboard itself while it is being arranged.
    if window.label() != LABEL {
        crate::only_main(&window)?;
    }
    let (pages, deck) = {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let before = (s.dashboard.clone(), s.deck.clone());
        s.dashboard = Dash { pages, ..before.0.clone() }.tidy();
        // A key made for one tile goes with that tile.
        s.deck = crate::deck::without_unused(before.1.clone(), &named_keys(&s.dashboard.pages));
        if let Err(e) = crate::store_settings(&s) {
            (s.dashboard, s.deck) = before;
            return Err(e);
        }
        (s.dashboard.pages.clone(), (s.deck != before.1).then(|| s.deck.clone()))
    };
    // A Terminal tile that was removed takes its shell with it.
    let keys: Vec<&str> = pages.iter().flat_map(|p| &p.tiles).filter(|t| t.kind == "term").filter_map(|t| t.options.get("key")?.as_str()).collect();
    crate::term::only(&keys);
    let _ = app.emit("dash", &pages);
    if let Some(deck) = deck {
        let _ = app.emit("deck", &deck);
    }
    Ok(state(&app))
}

/// The ids of the keys that the key tiles of all pages name.
pub fn named_keys(pages: &[Page]) -> Vec<String> {
    pages.iter().flat_map(|p| &p.tiles).filter(|t| t.kind == "key").filter_map(|t| Some(t.options.get("key")?.as_str()?.to_string())).collect()
}

/// Has the key tile `tile` name the key `id`. Ids of tiles are their own only within a page, so
/// without a page it is the only such tile there is, or the only one whose key is not `there`.
pub fn name_key(pages: &mut [Page], tile: &str, page: Option<usize>, id: &str, there: impl Fn(&str) -> bool) -> Result<(), String> {
    let mut found: Vec<&mut Tile> = pages.iter_mut().enumerate().filter(|(i, _)| page.is_none_or(|p| p == *i)).flat_map(|(_, p)| &mut p.tiles).filter(|t| t.kind == "key" && t.id == tile).collect();
    if found.len() > 1 {
        found.retain(|t| !t.options.get("key").and_then(|k| k.as_str()).is_some_and(&there));
        if found.len() != 1 {
            return Err("Two pages have a tile like that, so the key was not kept. Say which page it is on.".into());
        }
    }
    found.pop().ok_or("That tile is no longer there.")?.options.insert("key".into(), id.into());
    Ok(())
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

/// Whether the look has nothing behind the tiles, so that the window is to be seen through.
fn clear(app: &AppHandle) -> bool {
    dash_look(app.clone()).back == "clear"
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
        // So that a look with nothing behind the tiles shows what is behind the window. The page
        // paints its own colour for every other look.
        .transparent(true)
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
            WINDOW.store(0, Ordering::Relaxed);
            let _ = w.destroy();
            note(if d.on { "its screen is away, closed" } else { "off" });
        }
        (None, None) => {}
        (Some(r), Some(w)) => { os::place(&w, r, false); os::clear(&w, clear(app)); }
        (Some(r), None) => match open(app) {
            Ok(w) => {
                os::place(&w, r, true);
                // Coming onto a screen with another scaling, Windows may have resized it.
                os::place(&w, r, false);
                os::clear(&w, clear(app));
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
            { let st = app.state::<AppState>(); let mut s = st.settings.lock().unwrap(); s.dashboard.on = true; s.dashboard.screen = screen; }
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
    use windows_sys::Win32::Graphics::Gdi::{RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_BOTTOM, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SW_SHOWNOACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };

    /// Puts the window in its room and shows it, without giving it the keyboard. `first` also
    /// makes it a window that never takes it, and lays it below the others.
    pub fn place(w: &WebviewWindow, r: Rect, first: bool) {
        let Ok(h) = w.hwnd() else { return };
        let h = h.0 as HWND;
        super::WINDOW.store(h as isize, super::Ordering::Relaxed);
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

    /// Marks the window as one that may be seen through, or as a solid one again. The mark is
    /// what tells the live wallpaper, and the browser that draws it, that this window hides
    /// nothing: without it the wallpaper stops under a window that covers its screen. It still
    /// takes every touch and click, on a tile or between them.
    pub fn clear(w: &WebviewWindow, on: bool) {
        let Ok(h) = w.hwnd() else { return };
        let h = h.0 as HWND;
        let _one = STYLE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let want = if on { ex | WS_EX_LAYERED as isize } else { ex & !(WS_EX_LAYERED as isize) };
            if want != ex {
                SetWindowLongPtrW(h, GWL_EXSTYLE, want);
                if on {
                    // A layered window is not drawn until it is told how: whole, as it is.
                    SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA);
                } else {
                    // One that stops being layered is drawn anew, with all that is in it.
                    RedrawWindow(h, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN);
                }
            }
        }
    }

    /// The window's styles are read, changed and written whole, from more than one thread: one
    /// at a time, so that no change is lost.
    static STYLE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Lets the window take the keyboard and brings it to the front, or makes it again a window
    /// that never takes it, below the others. Says whether it has the keyboard afterwards.
    pub fn keyboard(w: &WebviewWindow, on: bool) -> bool {
        let Ok(h) = w.hwnd() else { return false };
        let h = h.0 as HWND;
        let _one = STYLE.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            if on {
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE as isize));
                SetForegroundWindow(h);
                GetForegroundWindow() == h
            } else {
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE as isize);
                SetWindowPos(h, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
                false
            }
        }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn place(_w: &tauri::WebviewWindow, _r: super::Rect, _first: bool) {}
    pub fn clear(_w: &tauri::WebviewWindow, _on: bool) {}
    pub fn keyboard(_w: &tauri::WebviewWindow, _on: bool) -> bool {
        false
    }
}

/// The one time the dashboard takes the keyboard: while a Terminal tile is typed into. It asks
/// for it when the tile is pressed and gives it up when anything else is, or when another
/// window is clicked. Says whether it has the keyboard now.
#[tauri::command(async)]
pub fn dash_keyboard(window: WebviewWindow, on: bool) -> Result<bool, String> {
    if window.label() != LABEL {
        return Err("Only the dashboard asks for this.".into());
    }
    let has = os::keyboard(&window, on);
    if has {
        let _ = window.set_focus();
    }
    Ok(has)
}

/// A timer on the dashboard ran out, and Windows says so from Ace Rig's tray icon, with whatever
/// sound Windows gives a notification. The words are ours: the page only says that one ran out.
#[tauri::command(async)]
pub fn dash_timer_done(app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    crate::quick::from_our_controls(window.label())?;
    crate::notify::say(&app, "Timer", "A timer on the dashboard has run out.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_a_style_there_is_and_colours_that_are_colours() {
        assert_eq!(Look::default().style, "dither");
        let l = Look { style: "neon".into(), accent: "#FF4FD8".into(), ground: "red".into(), line: "#12345g".into(), label: "#FF7A45".into(), data: "cyan".into(), ..Look::default() }.tidy();
        assert_eq!(l, Look { style: "dither".into(), accent: "#ff4fd8".into(), label: "#ff7a45".into(), ..Look::default() });
        assert_eq!(Look { style: "plain".into(), ..Look::default() }.tidy().style, "plain");
        // The background: a kind there is, a picture that is a picture, tiles that can still be read.
        let l = Look { page: "#101014".into(), ink: "white".into(), tint: "#00FF00".into(), key: "#333".into(), back: "picture".into(), picture: "  D:\\Pictures\\Sky.JPG ".into(), glass: 200, ..Look::default() }.tidy();
        assert_eq!((l.page.as_str(), l.ink.as_str(), l.tint.as_str(), l.key.as_str()), ("#101014", "", "#00ff00", ""));
        assert_eq!((l.back.as_str(), l.picture.as_str(), l.glass), ("picture", "D:\\Pictures\\Sky.JPG", GLASS_MOST));
        let l = Look { back: "picture".into(), picture: "D:\\run.exe".into(), ..Look::default() }.tidy();
        assert_eq!((l.back.as_str(), l.picture.as_str()), ("", ""));
        assert_eq!(Look { back: "video".into(), ..Look::default() }.tidy().back, "");
        assert_eq!(Look { back: "wallpaper".into(), ..Look::default() }.tidy().back, "wallpaper");
        // Nothing behind the tiles at all, tiles that may be wholly see-through, and a shade
        // that always leaves some of the background.
        let l = Look { back: "clear".into(), glass: 200, veil: 200, ..Look::default() }.tidy();
        assert_eq!((l.back.as_str(), l.glass, l.veil), ("clear", 100, VEIL_MOST));
        // Tiles without their line, or with nothing round them at all; anything else is the line.
        assert_eq!(["none", "bare", "dotted"].map(|e| Look { edge: e.into(), ..Look::default() }.tidy().edge), ["none", "", ""]);
        // What is flat: only what there is, each once, in one order.
        let flat = |all: &[&str]| Look { flat: all.iter().map(|s| s.to_string()).collect(), ..Look::default() }.tidy().flat;
        assert_eq!(flat(&["bars", "band", "bars", "keys"]), ["band", "bars"]);
        assert!(flat(&[]).is_empty() && serde_json::from_str::<Look>(r#"{"style":"plain"}"#).unwrap().tidy().flat.is_empty());
        // A look saved before there was a shade has none.
        assert_eq!(serde_json::from_str::<Look>(r#"{"style":"plain","glass":40}"#).unwrap().tidy().veil, 0);
        // A window marked as layered is one the wallpaper does not stop under.
        assert!(crate::wallpaper::see_through(0x0008_0000));
        assert_eq!((picture_kind("a.PNG"), picture_kind("a.png.exe"), picture_kind("a.webp")), (Some("image/png"), None, Some("image/webp")));
        assert_eq!((base64(b""), base64(b"f"), base64(b"fo"), base64(b"foo"), base64(b"foob")), ("".into(), "Zg==".into(), "Zm8=".into(), "Zm9v".into(), "Zm9vYg==".to_string()));
        // Themes: named, one of each name, their looks tidied, and no more than there is room for.
        let named = |n: &str| Theme { name: n.into(), look: Look { accent: "RED".into(), ..Look::default() } };
        let t = tidy_themes(vec![named("  Night   shift "), named("night shift"), named(""), named("Day")]);
        assert_eq!(t.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Night shift", "Day"]);
        assert_eq!(t[0].look, Look::default());
        assert_eq!(tidy_themes((0..40).map(|i| named(&format!("t{i}"))).collect()).len(), THEMES_MOST);
        // A colour is never a way to hand a page anything else.
        assert_eq!(Look { accent: "#fff;x".into(), ..Look::default() }.tidy().accent, "");
        let read = |v: serde_json::Value| look_lenient(v).unwrap();
        assert_eq!(read(serde_json::json!("nonsense")), Look::default());
        assert_eq!(read(serde_json::json!({ "style": "plain", "accent": "#00ff00" })), Look { style: "plain".into(), accent: "#00ff00".into(), ..Look::default() });
    }
    fn place(id: &str, rect: Rect, work: Rect) -> Place {
        Place { id: id.into(), name: "Screen".into(), rect, work, main: false }
    }

    fn on(screen: &str) -> Dash {
        Dash { on: true, screen: screen.into(), ..Dash::default() }
    }

    #[test]
    fn it_is_on_its_own_screen_or_nowhere() {
        let main = place("a", (0, 0, 2560, 1440), (0, 0, 2560, 1392));
        let spare = place("b", (2560, 0, 4480, 720), (2560, 0, 4480, 672));
        let both = [main.clone(), spare.clone()];
        assert_eq!(room(&on("b"), &both), Some((2560, 0, 4480, 672)));
        // Unplugged: not on the main screen instead.
        assert_eq!(room(&on("b"), &[main]), None);
        assert_eq!(room(&Dash { on: false, ..on("b") }, &both), None);
        assert_eq!(room(&on(""), &both), None);
    }

    #[test]
    fn it_never_counts_as_a_full_screen_app() {
        // No taskbar on that screen: the room would be the whole of it.
        let bare = place("b", (2560, 0, 4480, 720), (2560, 0, 4480, 720));
        let r = room(&on("b"), &[bare.clone()]).unwrap();
        assert_eq!(r, bare.rect, "all of it, with no row left bare");
        // The taskbar and the dock know the window by its handle, whatever its size.
        assert!(!is(0) && !is(77));
        WINDOW.store(77, Ordering::Relaxed);
        assert!(is(77) && !is(78));
        WINDOW.store(0, Ordering::Relaxed);
        // A taskbar that hides gives its strip back, and the page with it.
        let hidden = place("b", (0, 0, 1920, 720), (-1, -1, 1921, 721));
        assert_eq!(room(&on("b"), &[hidden]), Some((0, 0, 1920, 720)));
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

    fn lap(a: &Tile, b: &Tile) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    #[test]
    fn the_first_layout_fits_its_grid_and_nothing_overlaps() {
        let p = Page::first();
        assert_eq!(p.clone().tidy(1), p, "tidying changes nothing in it");
        for (i, a) in p.tiles.iter().enumerate() {
            assert!(a.x + a.w <= p.columns && a.y + a.h <= p.rows, "{a:?}");
            assert!(p.tiles[i + 1..].iter().all(|b| !lap(a, b)), "{a:?}");
        }
    }

    #[test]
    fn a_layout_is_kept_within_the_limits() {
        let wild = serde_json::json!({ "pages": [{ "name": "  A very long name for one page indeed  ", "columns": 99, "rows": 0, "tiles": [
            { "id": "Clock!", "kind": "clock", "x": 50, "y": 50, "w": 0, "h": 99 },
            { "id": "clock", "kind": "clock" },
            { "kind": "chart", "options": { "metric": "fps" } },
            { "kind": "run", "options": { "command": "format c:" } },
            { "kind": "chart", "options": { "metric": "net", "path": "x".repeat(200), "deep": { "a": 1 }, "on": true } },
        ] }] });
        let d = read(&wild);
        let p = &d.pages[0];
        assert_eq!((p.name.as_str(), p.columns, p.rows), ("A very long name for one", 24, 2));
        assert_eq!(p.tiles.iter().map(|t| t.kind.as_str()).collect::<Vec<_>>(), ["clock", "clock", "chart", "chart"], "a kind that is not known is dropped");
        assert_eq!(p.tiles.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["lock", "clock", "t1", "t2"], "ids are plain and no two alike");
        assert_eq!((p.tiles[0].x, p.tiles[0].y, p.tiles[0].w, p.tiles[0].h), (23, 0, 1, 2));
        assert_eq!(p.tiles[2].options["metric"], "cpu");
        assert_eq!(p.tiles[3].options.keys().collect::<Vec<_>>(), ["metric", "on"], "only short plain values stay");
        assert_eq!(d.clone().tidy(), d);
    }

    #[test]
    fn one_bad_page_or_tile_does_not_lose_the_rest() {
        let d = read(&serde_json::json!({ "on": true, "screen": "b", "pages": ["nonsense", { "name": "Mine", "tiles": [{ "kind": "clock", "x": "left" }, { "kind": "keys", "x": 1 }] }] }));
        assert!(d.on && d.screen == "b");
        assert_eq!(d.pages.len(), 1);
        assert_eq!((d.pages[0].name.as_str(), d.pages[0].tiles.len(), d.pages[0].tiles[0].kind.as_str()), ("Mine", 1, "keys"));
        // None left, or one saved before there were pages: the first layout.
        assert_eq!(read(&serde_json::json!({ "on": true, "screen": "b", "pages": [] })).pages, vec![Page::first()]);
        assert_eq!(read(&serde_json::json!({ "on": true, "screen": "b" })).pages, vec![Page::first()]);
        assert_eq!(read(&serde_json::json!("nonsense")), Dash::default());
    }

    #[test]
    fn only_key_tiles_name_keys_on_whichever_page_they_are() {
        let on = |id: &str, kind: &str, key: serde_json::Value| tile(id, kind, (0, 0, 1, 1), &[("key", key)]);
        let pages = vec![Page { tiles: vec![on("a", "key", "d1".into()), on("b", "term", "t1".into()), on("c", "key", 7.into()), tile("d", "key", (0, 0, 1, 1), &[])], ..Page::default() }, Page { tiles: vec![on("a", "key", "d2".into())], ..Page::default() }];
        let d = Dash { pages, ..Dash::default() }.tidy();
        assert_eq!(d.pages[0].tiles.len(), 4, "a key tile is a kind that is kept");
        assert_eq!(named_keys(&d.pages), ["d1", "d2"]);
    }

    #[test]
    fn there_are_never_more_pages_or_tiles_than_the_limits() {
        let many = Dash { pages: vec![Page { tiles: vec![tile("", "keys", (0, 0, 1, 1), &[]); 60], ..Page::default() }; 20], ..Dash::default() }.tidy();
        assert_eq!((many.pages.len(), many.pages[0].tiles.len(), many.pages[7].name.as_str()), (MOST_PAGES, MOST_TILES, "Page 8"));
    }

    #[test]
    fn a_settings_file_without_it_reads_as_off() {
        let s: crate::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.dashboard, Dash::default());
        assert!(!s.dashboard.on);
    }
}
