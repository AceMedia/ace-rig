//! A whole setup as a file: how Ace Rig looks and, if wanted, how it behaves, to keep or to give
//! to somebody. `rig/docs/TALKFUSE.md` says what this is the first piece of.
//!
//! A setup is data in named parts. Each part is read by itself, value by value, so one that
//! cannot be understood is left out and the rest still applies. Two rules decide what a part
//! may hold:
//!
//! - Nothing that is run. No pinned apps, no keys of the dashboard, no hooks.
//! - A choice travels, a consent does not. A setup may fill the dock in. It never turns the
//!   dock, the dashboard or anything else on, and it never says which screen.
//!
//! Paths, towns and the names of other computers stay out as well, on the way out and again on
//! the way in: whoever wrote the file may not have left them out.
//!
//! Before a setup is taken, the settings as they were are written to `setup-before.json`, and
//! one press puts back the parts that were changed.

use crate::dock::model::Dock;
use crate::{colours, dash, modes, notify, wallpaper, AppState, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

const FORMAT: &str = "ace-rig-setup";
pub const VERSION: u32 = 1;
/// A setup is a few KB. Anything much larger is not one.
const LARGEST: usize = 256 * 1024;
const NOT_ONE: &str = "This is not a setup from Ace Rig.";

/// The parts: id, name, and whether it is a look. A theme is the looks; a setup is all of them.
pub const PARTS: [(&str, &str, bool); 8] = [
    ("app", "Ace Rig's own look", true),
    ("windows", "Window look", true),
    ("colours", "Kept colours", true),
    ("dock", "Dock layout", true),
    ("taskbar", "Taskbar size and shape", true),
    ("wallpaper", "Wallpaper", true),
    ("dashboard", "Dashboard pages", true),
    ("behaviour", "How Ace Rig behaves", false),
];

/// The parts that are kept outside the settings file, by the Style pages and the colour picker.
/// Each is taken and put back by its own module.
const OUTSIDE: [&str; 2] = ["windows", "colours"];

/// What those parts are now.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Outside {
    /// The look of windows, as `style::shared` writes it.
    windows: Option<Value>,
    /// The colours saved for the picker.
    colours: Option<Vec<Value>>,
}

impl Outside {
    fn now() -> Outside {
        Outside { windows: crate::style::shared(), colours: colours::shared().ok() }
    }
}

/// What says where somebody lives or which computers they have, in a tile or a piece.
const PERSONAL: [&str; 6] = ["town", "country", "region", "lat", "lon", "host"];
const MOST_IN_PLAYLIST: usize = 50;

// ---------- reading single values ----------

fn word<'a>(v: &'a Value, key: &str, of: &[&str]) -> Option<&'a str> {
    v[key].as_str().filter(|t| of.contains(t))
}

/// The name of something Ace Rig draws itself, such as a scene. Never a path.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.len() <= 40 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn number(v: &Value, key: &str, low: u64, high: u64) -> Option<u64> {
    v[key].as_f64().filter(|n| n.is_finite()).map(|n| (n.max(0.0) as u64).clamp(low, high))
}

fn title(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_string()
}

// ---------- the parts, out ----------

fn app_out(s: &Settings) -> Value {
    json!({ "theme": s.theme, "accent": s.accent, "corners": s.corners, "backdrop": s.backdrop, "tray_icon": s.tray_icon, "tray_tint": s.tray_tint, "glitch": s.glitch, "click_sounds": s.click_sounds })
}

fn wallpaper_out(w: &wallpaper::Wallpaper, left_out: &mut Vec<String>) -> Option<Value> {
    match w.kind.as_str() {
        "scene" if plain(&w.scene) => Some(json!({ "kind": "scene", "scene": w.scene })),
        "playlist" => {
            let scenes: Vec<&String> = w.playlist.iter().filter(|e| plain(e)).collect();
            if scenes.len() < w.playlist.len() {
                left_out.push("The videos in the wallpaper's playlist: they are files on this PC.".into());
            }
            (!scenes.is_empty()).then(|| json!({ "kind": "playlist", "playlist": scenes, "rotate_mins": w.rotate_mins }))
        }
        "video" => {
            left_out.push("The wallpaper: it is a video file on this PC.".into());
            None
        }
        // No wallpaper is not a look to hand on: it would take somebody's own away.
        _ => None,
    }
}

/// Only short plain choices, and none that say where or who. A key tile comes without its key:
/// the key stays here, and elsewhere the tile must not find another one by the same id. Says
/// whether a choice was dropped, and whether a key was.
fn only_choices(pages: &mut [dash::Page]) -> (bool, bool) {
    let (mut dropped, mut keys) = (false, false);
    for t in pages.iter_mut().flat_map(|p| &mut p.tiles) {
        if t.kind == "key" {
            keys |= t.options.remove("key").is_some();
        }
        let before = t.options.len();
        t.options.retain(|k, v| !PERSONAL.contains(&k.as_str()) && !v.is_object() && !v.is_array() && !v.as_str().is_some_and(|s| s.contains(['\\', '/', ':'])));
        dropped |= t.options.len() != before;
    }
    (dropped, keys)
}

fn dashboard_out(d: &dash::Dash, left_out: &mut Vec<String>) -> Value {
    let mut pages = d.pages.clone();
    let (dropped, keys) = only_choices(&mut pages);
    if dropped {
        left_out.push("The towns and computers on the dashboard's tiles.".into());
    }
    if keys {
        left_out.push("What the keys on the dashboard do: their tiles come without a key.".into());
    }
    json!({ "pages": pages })
}

fn dock_out(d: &Dock, left_out: &mut Vec<String>) -> Value {
    let strips = d.shared();
    if strips != d.strips {
        left_out.push("The pictures, folders and towns on the dock.".into());
    }
    if !d.pins.is_empty() {
        left_out.push("The apps pinned to the dock.".into());
    }
    json!({ "strips": strips })
}

fn behaviour_out(s: &Settings) -> Value {
    json!({
        "sample_ms": s.sample_ms,
        "glitch_cpu_percent": s.glitch_cpu_percent,
        "show_cpu_icon": s.show_cpu_icon,
        "show_mem_icon": s.show_mem_icon,
        "close_to_tray": s.close_to_tray,
        "hover_open": s.hover_open,
        "match_taskbar": s.match_taskbar,
        "confirm_shutdown": s.confirm_shutdown,
        "wallpaper_pause_fullscreen": s.wallpaper.pause_fullscreen,
        "wallpaper_pause_battery": s.wallpaper.pause_battery,
        "notifications": { "spot": s.notifications.spot, "padding": s.notifications.padding },
        "modes": modes::shared(&s.modes),
    })
}

/// The setup as text, and what of the chosen parts could not go into it.
pub fn write(s: &Settings, o: &Outside, name: &str, parts: &[String]) -> Result<(String, Vec<String>), String> {
    let mut left_out = Vec::new();
    let mut out = Map::new();
    for (id, _, _) in PARTS.iter().filter(|p| parts.iter().any(|c| c.as_str() == p.0)) {
        let part = match *id {
            "app" => Some(app_out(s)),
            "windows" => o.windows.clone(),
            // None kept is not a part: there is nothing in it to take.
            "colours" => o.colours.as_ref().filter(|c| !c.is_empty()).map(|c| json!({ "saved": c })),
            "taskbar" => Some(s.taskbar.shared()),
            "dock" => Some(dock_out(&s.dock, &mut left_out)),
            "wallpaper" => wallpaper_out(&s.wallpaper, &mut left_out),
            "dashboard" => Some(dashboard_out(&s.dashboard, &mut left_out)),
            _ => Some(behaviour_out(s)),
        };
        if let Some(p) = part {
            out.insert(id.to_string(), p);
        }
    }
    if out.is_empty() {
        return Err("There is nothing to save: choose at least one part.".into());
    }
    let text = serde_json::to_string_pretty(&json!({ "format": FORMAT, "version": VERSION, "name": title(name), "parts": out })).map_err(|e| e.to_string())?;
    Ok((text, left_out))
}

// ---------- the parts, in ----------

fn app_in(v: &Value, s: &mut Settings) -> bool {
    if !v.is_object() {
        return false;
    }
    if let Some(t) = word(v, "theme", &["system", "dark", "light"]) {
        s.theme = t.into();
    }
    if let Some(t) = v["accent"].as_str() {
        s.accent = colours::tidy(t);
    }
    if let Some(t) = word(v, "corners", &["round", "squircle"]) {
        s.corners = t.into();
    }
    if let Some(t) = v["backdrop"].as_str().filter(|t| plain(t)) {
        s.backdrop = t.into();
    }
    if let Some(t) = word(v, "tray_icon", &["spliced", "combined", "acemedia", "host"]) {
        s.tray_icon = t.into();
    }
    // A colour, or empty for the mark's own. "windows" is only for the accent.
    if let Some(t) = v["tray_tint"].as_str().map(colours::tidy).filter(|t| t != "windows") {
        s.tray_tint = t;
    }
    if let Some(b) = v["glitch"].as_bool() {
        s.glitch = b;
    }
    if let Some(b) = v["click_sounds"].as_bool() {
        s.click_sounds = b;
    }
    true
}

/// Which screens show it, the video and the pauses stay as they are here.
fn wallpaper_in(v: &Value, w: &mut wallpaper::Wallpaper) -> bool {
    match (word(v, "kind", &["scene", "playlist"]), v["scene"].as_str().filter(|t| plain(t))) {
        (Some("scene"), Some(scene)) => {
            w.kind = "scene".into();
            w.scene = scene.into();
            true
        }
        (Some("playlist"), _) => {
            let scenes: Vec<String> = v["playlist"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|t| plain(t)).take(MOST_IN_PLAYLIST).map(Into::into).collect();
            if scenes.is_empty() {
                return false;
            }
            w.kind = "playlist".into();
            w.playlist = scenes;
            if let Some(m) = number(v, "rotate_mins", 1, 1440) {
                w.rotate_mins = m as u32;
            }
            true
        }
        _ => false,
    }
}

/// Whether it is on and on which screen stay as they are here.
fn dashboard_in(v: &Value, d: &mut dash::Dash) -> bool {
    let Some(mut pages) = dash::pages(&v["pages"]).filter(|p| !p.is_empty()) else { return false };
    only_choices(&mut pages);
    *d = dash::Dash { pages, ..d.clone() }.tidy();
    true
}

fn behaviour_in(v: &Value, s: &mut Settings) -> bool {
    if !v.is_object() {
        return false;
    }
    if let Some(n) = number(v, "sample_ms", 500, 10_000) {
        s.sample_ms = n;
    }
    if let Some(n) = number(v, "glitch_cpu_percent", 1, 100) {
        s.glitch_cpu_percent = n as f32;
    }
    for (key, to) in [
        ("show_cpu_icon", &mut s.show_cpu_icon),
        ("show_mem_icon", &mut s.show_mem_icon),
        ("close_to_tray", &mut s.close_to_tray),
        ("hover_open", &mut s.hover_open),
        ("match_taskbar", &mut s.match_taskbar),
        ("confirm_shutdown", &mut s.confirm_shutdown),
        ("wallpaper_pause_fullscreen", &mut s.wallpaper.pause_fullscreen),
        ("wallpaper_pause_battery", &mut s.wallpaper.pause_battery),
    ] {
        if let Some(b) = v[key].as_bool() {
            *to = b;
        }
    }
    // Where the pop-ups go, not whether Ace Rig moves them at all.
    let n = &v["notifications"];
    if let Ok(spot) = serde_json::from_value::<notify::Spot>(n["spot"].clone()) {
        s.notifications.spot = spot;
    }
    if let Some(p) = number(n, "padding", 0, notify::MOST_PADDING as u64) {
        s.notifications.padding = p as u32;
    }
    modes::take(&mut s.modes, &v["modes"]);
    true
}

/// A setup that was read: its name and its parts as they came.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub name: String,
    parts: Map<String, Value>,
}

pub fn read(text: &str) -> Result<Setup, String> {
    if text.len() > LARGEST {
        return Err(NOT_ONE.into());
    }
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| NOT_ONE)?;
    if v["format"] != FORMAT {
        return Err(NOT_ONE.into());
    }
    if v["version"].as_u64().unwrap_or(0) > VERSION as u64 {
        return Err("This setup was made by a later version of Ace Rig.".into());
    }
    let parts = v["parts"].as_object().cloned().ok_or(NOT_ONE)?;
    Ok(Setup { name: title(v["name"].as_str().unwrap_or_default()), parts })
}

impl Setup {
    /// Puts one part onto the settings. False when there is no such part, or nothing of it
    /// could be used.
    fn part_onto(&self, id: &str, s: &mut Settings) -> bool {
        let Some(v) = self.parts.get(id) else { return false };
        match id {
            "app" => app_in(v, s),
            "dock" => s.dock.take(&v["strips"]).is_ok(),
            "taskbar" => s.taskbar.take(v),
            "wallpaper" => wallpaper_in(v, &mut s.wallpaper),
            "dashboard" => dashboard_in(v, &mut s.dashboard),
            "behaviour" => behaviour_in(v, s),
            _ => false,
        }
    }

    /// Puts the chosen parts onto the settings, and says which of them were there to use.
    pub fn onto(&self, s: &mut Settings, chosen: &[String]) -> Vec<String> {
        PARTS.iter().map(|p| p.0).filter(|id| chosen.iter().any(|c| c.as_str() == *id)).filter(|id| self.part_onto(id, s)).map(String::from).collect()
    }

    /// One of the parts kept outside the settings, if it was chosen and is there to use: the
    /// look of windows as a look, or the kept colours as a list with a colour in it.
    fn outside(&self, id: &str, chosen: &[String]) -> Option<&Value> {
        let v = self.parts.get(id).filter(|_| chosen.iter().any(|c| c == id))?;
        match id {
            "windows" => Some(v).filter(|v| crate::style::is_one(v)),
            "colours" => Some(&v["saved"]).filter(|l| colours::adds(&[], l) > 0),
            _ => None,
        }
    }

    /// What it holds, for the person to look at before anything changes.
    pub fn told(&self, s: &Settings, o: &Outside) -> Told {
        let mut parts = Vec::new();
        let mut unreadable = Vec::new();
        let every: Vec<String> = PARTS.iter().map(|p| p.0.to_string()).collect();
        for (id, name, _) in PARTS.iter().filter(|p| self.parts.contains_key(p.0)) {
            if OUTSIDE.contains(id) {
                match self.outside(id, &every) {
                    // What cannot be compared is shown as different.
                    Some(v) if *id == "windows" => parts.push(Found { id: *id, name: *name, changes: o.windows.as_ref().is_none_or(|now| !crate::style::same(now, v)) }),
                    Some(v) => parts.push(Found { id: *id, name: *name, changes: o.colours.as_ref().is_none_or(|now| colours::adds(now, v) > 0) }),
                    None => unreadable.push(name.to_string()),
                }
                continue;
            }
            let mut next = s.clone();
            if self.part_onto(id, &mut next) {
                parts.push(Found { id: *id, name: *name, changes: differs(id, s, &next) });
            } else {
                unreadable.push(name.to_string());
            }
        }
        let unknown = self.parts.keys().filter(|k| !PARTS.iter().any(|p| p.0 == k.as_str())).map(|k| title(k)).collect();
        Told { name: self.name.clone(), parts, unreadable, unknown }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Found {
    id: &'static str,
    name: &'static str,
    /// Taking it would change something here.
    changes: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Told {
    name: String,
    parts: Vec<Found>,
    /// Parts that are there and cannot be used.
    unreadable: Vec<String>,
    /// Parts this version does not know.
    unknown: Vec<String>,
}

// ---------- putting back ----------

/// Copies what a part may change from one set of settings to another, all of it: also the
/// paths and towns that a setup never holds, since this is for putting back what was here.
fn copy(id: &str, from: &Settings, to: &mut Settings) {
    match id {
        "app" => {
            (to.theme, to.accent, to.corners, to.backdrop) = (from.theme.clone(), from.accent.clone(), from.corners.clone(), from.backdrop.clone());
            (to.tray_icon, to.tray_tint, to.glitch, to.click_sounds) = (from.tray_icon.clone(), from.tray_tint.clone(), from.glitch, from.click_sounds);
        }
        "dock" => (to.dock.strips, to.dock.layout) = (from.dock.strips.clone(), from.dock.layout.clone()),
        "taskbar" => {
            let (t, f) = (&mut to.taskbar, &from.taskbar);
            (t.size_side, t.size_flat, t.align, t.look) = (f.size_side, f.size_flat, f.align, f.look.clone());
            (t.reveal_ms, t.linger_ms, t.slide_ms) = (f.reveal_ms, f.linger_ms, f.slide_ms);
        }
        "wallpaper" => {
            let w = &from.wallpaper;
            (to.wallpaper.kind, to.wallpaper.scene, to.wallpaper.video, to.wallpaper.playlist, to.wallpaper.rotate_mins) = (w.kind.clone(), w.scene.clone(), w.video.clone(), w.playlist.clone(), w.rotate_mins);
            to.wallpaper.tune = w.tune.clone();
        }
        "dashboard" => to.dashboard.pages = from.dashboard.pages.clone(),
        "behaviour" => {
            (to.sample_ms, to.glitch_cpu_percent, to.show_cpu_icon, to.show_mem_icon) = (from.sample_ms, from.glitch_cpu_percent, from.show_cpu_icon, from.show_mem_icon);
            (to.close_to_tray, to.hover_open, to.match_taskbar, to.confirm_shutdown) = (from.close_to_tray, from.hover_open, from.match_taskbar, from.confirm_shutdown);
            (to.wallpaper.pause_fullscreen, to.wallpaper.pause_battery) = (from.wallpaper.pause_fullscreen, from.wallpaper.pause_battery);
            (to.notifications.spot, to.notifications.padding) = (from.notifications.spot, from.notifications.padding);
            to.modes = from.modes.clone();
        }
        _ => {}
    }
}

fn differs(id: &str, a: &Settings, b: &Settings) -> bool {
    let mut c = a.clone();
    copy(id, b, &mut c);
    serde_json::to_value(&c).ok() != serde_json::to_value(a).ok()
}

/// The settings as they were before a setup was taken, and the parts it changed.
#[derive(Serialize, Deserialize)]
struct Before {
    name: String,
    parts: Vec<String>,
    settings: Settings,
    /// Not in a note from the first version, which knew no such parts.
    #[serde(default)]
    outside: Outside,
}

fn keep(file: &Path, name: &str, parts: &[String], settings: &Settings, outside: &Outside) -> Result<(), String> {
    let text = serde_json::to_string(&Before { name: name.into(), parts: parts.to_vec(), settings: settings.clone(), outside: outside.clone() }).map_err(|e| e.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, text).map_err(|e| format!("What is set now could not be kept for undo, so nothing was changed: {e}"))
}

fn kept(file: &Path) -> Option<Before> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

/// Puts back the parts a setup changed, and leaves everything that was changed since alone.
fn back(b: &Before, s: &mut Settings) {
    for id in &b.parts {
        copy(id, &b.settings, s);
    }
    s.dock = s.dock.clone().clean();
    s.dashboard = s.dashboard.clone().tidy();
    if b.parts.iter().any(|p| p == "dashboard") {
        // Keys made for a tile went with it when the other pages were saved.
        let named = dash::named_keys(&s.dashboard.pages);
        let mut keys = s.deck.clone();
        keys.extend(b.settings.deck.iter().filter(|k| k.single && named.contains(&k.id) && !s.deck.iter().any(|o| o.id == k.id)).cloned());
        s.deck = crate::deck::tidy(keys, false).unwrap_or_else(|_| s.deck.clone());
    }
}

// ---------- for the page ----------

fn file() -> PathBuf {
    crate::data_dir().join("setup-before.json")
}

#[derive(Serialize)]
pub struct State {
    parts: Vec<(&'static str, &'static str, bool)>,
    /// The name of the setup whose taking can be undone, if there is one. It may be empty.
    before: Option<String>,
    /// Parts that were asked for just now and could not be changed, each with why.
    trouble: Vec<String>,
}

fn state() -> State {
    State { parts: PARTS.to_vec(), before: kept(&file()).map(|b| b.name), trouble: Vec::new() }
}

/// In the order the parts are listed.
fn in_order(ids: &[String]) -> Vec<String> {
    PARTS.iter().map(|p| p.0).filter(|id| ids.iter().any(|c| c == id)).map(String::from).collect()
}

/// Changes one of the parts kept outside the settings to `to`, and says why if it cannot.
fn set_outside(id: &str, to: Option<&Value>, put_back: bool) -> Option<String> {
    let name = PARTS.iter().find(|p| p.0 == id).map_or(id, |p| p.1);
    let done = match (id, to) {
        ("windows", Some(v)) => crate::style::take(v),
        ("colours", Some(Value::Array(list))) if put_back => colours::put_back(list),
        ("colours", Some(v)) => colours::take(v),
        // It could not be read when the setup was taken, so it was not changed either.
        _ => Ok(()),
    };
    done.err().map(|e| format!("{name}: {e}"))
}

/// Makes what runs follow settings that were changed as a whole.
fn settle(app: &AppHandle, before: &Settings, now: &Settings) {
    for (id, show) in [("cpu", now.show_cpu_icon), ("mem", now.show_mem_icon)] {
        if let Some(t) = app.tray_by_id(id) {
            let _ = t.set_visible(show);
        }
    }
    let _ = app.emit("settings", now.clone());
    if before.dock != now.dock {
        crate::dock::refresh(app);
    }
    if before.deck != now.deck {
        let _ = app.emit("deck", &now.deck);
    }
    if before.dashboard.pages != now.dashboard.pages {
        let _ = app.emit("dash", &now.dashboard.pages);
    }
    if before.notifications != now.notifications {
        notify::refresh(app);
    }
    if before.taskbar != now.taskbar {
        crate::bar::refresh(app);
    }
    if before.wallpaper != now.wallpaper {
        crate::wallpaper_later(app);
    }
    if before.modes != now.modes {
        let app = app.clone();
        std::thread::spawn(move || modes::refresh(&app));
    }
}

/// Changes the settings as a whole. Nothing changes if `f` fails or they cannot be written.
fn change(app: &AppHandle, f: impl FnOnce(&mut Settings) -> Result<(), String>) -> Result<(), String> {
    let (before, now) = {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let mut next = s.clone();
        f(&mut next)?;
        crate::store_settings(&next)?;
        let before = std::mem::replace(&mut *s, next.clone());
        (before, next)
    };
    settle(app, &before, &now);
    Ok(())
}

#[tauri::command(async)]
pub fn setup_state() -> State {
    state()
}

#[derive(Serialize)]
pub struct Saved {
    text: String,
    left_out: Vec<String>,
}

/// The chosen parts as text for a file. Changes nothing.
#[tauri::command(async)]
pub fn setup_save(app: AppHandle, window: WebviewWindow, name: String, parts: Vec<String>) -> Result<Saved, String> {
    crate::only_main(&window)?;
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    write(&s, &Outside::now(), &name, &parts).map(|(text, left_out)| Saved { text, left_out })
}

/// What a file holds and what taking it would change. Changes nothing.
#[tauri::command(async)]
pub fn setup_look(app: AppHandle, window: WebviewWindow, text: String) -> Result<Told, String> {
    crate::only_main(&window)?;
    let s = app.state::<AppState>().settings.lock().unwrap().clone();
    Ok(read(&text)?.told(&s, &Outside::now()))
}

/// Takes the chosen parts of a file. What was there is kept first, for `setup_undo`.
#[tauri::command(async)]
pub fn setup_take(app: AppHandle, window: WebviewWindow, text: String, parts: Vec<String>) -> Result<State, String> {
    crate::only_main(&window)?;
    let setup = read(&text)?;
    let was = app.state::<AppState>().settings.lock().unwrap().clone();
    // Tried on a copy first, to know which parts there are to take.
    let mut done = setup.onto(&mut was.clone(), &parts);
    done.extend(OUTSIDE.iter().filter(|id| setup.outside(id, &parts).is_some()).map(|id| id.to_string()));
    if done.is_empty() {
        return Err("Nothing of this setup was chosen, or nothing of it could be used.".into());
    }
    keep(&file(), &setup.name, &in_order(&done), &was, &Outside::now())?;
    // These two can be refused, as before the window tools have started. The rest is still taken.
    let trouble: Vec<String> = OUTSIDE.iter().filter_map(|id| set_outside(id, setup.outside(id, &parts), false)).collect();
    change(&app, |s| {
        setup.onto(s, &parts);
        Ok(())
    })?;
    Ok(State { trouble, ..state() })
}

/// Puts back what the last setup changed.
#[tauri::command(async)]
pub fn setup_undo(app: AppHandle, window: WebviewWindow) -> Result<State, String> {
    crate::only_main(&window)?;
    let b = kept(&file()).ok_or("There is nothing to put back.")?;
    let was = |id: &str| b.parts.iter().any(|p| p == id);
    let colours = b.outside.colours.clone().map(Value::Array);
    let mut trouble = Vec::new();
    trouble.extend(set_outside("windows", b.outside.windows.as_ref().filter(|_| was("windows")), true));
    trouble.extend(set_outside("colours", colours.as_ref().filter(|_| was("colours")), true));
    change(&app, |s| {
        back(&b, s);
        Ok(())
    })?;
    // The note stays while something is still to be put back, so it can be tried again.
    if trouble.is_empty() {
        let _ = std::fs::remove_file(file());
    }
    Ok(State { trouble, ..state() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::model::Pin;

    fn all() -> Vec<String> {
        PARTS.iter().map(|p| p.0.to_string()).collect()
    }

    fn looks() -> Vec<String> {
        PARTS.iter().filter(|p| p.2).map(|p| p.0.to_string()).collect()
    }

    /// Those of the parts that are in the settings file.
    fn inside(parts: Vec<String>) -> Vec<String> {
        parts.into_iter().filter(|p| !OUTSIDE.contains(&p.as_str())).collect()
    }

    fn a_look() -> Value {
        json!({ "format": "ace-rig-look", "version": 1, "name": "", "parts": { "corners": { "style": "round" } } })
    }

    /// Settings with something personal in every place a setup looks at.
    fn mine() -> Settings {
        let mut s = Settings { theme: "dark".into(), accent: "#ff4fd8".into(), corners: "squircle".into(), backdrop: "rain".into(), tray_icon: "host".into(), tray_tint: "#3a86ff".into(), glitch: false, sample_ms: 2000, hover_open: false, ..Settings::default() };
        s.dock.on = true;
        s.dock.kept = true;
        s.dock.weather = true;
        s.dock.pins = vec![Pin { id: r"c:\tools\secret.exe".into(), name: "Secret".into(), path: r"C:\tools\secret.exe".into(), args: "--token abc".into(), icon: r"C:\Users\me\icon.png".into() }];
        s.dock.strips[0].skin.picture = r"C:\Users\me\Pictures\back.png".into();
        let piece = &mut s.dock.strips[0].groups[0].pieces[0];
        piece.kind = "weather".into();
        piece.options.insert("town".into(), "Sheffield".into());
        piece.options.insert("path".into(), r"C:\Users\me\Documents".into());
        s.wallpaper = wallpaper::Wallpaper { kind: "playlist".into(), playlist: vec!["rain".into(), r"C:\Users\me\Videos\clip.mp4".into(), "stars".into()], video: r"C:\Users\me\Videos\clip.mp4".into(), screens: vec!["screen-7".into()], rotate_mins: 30, ..Default::default() };
        s.dashboard.on = true;
        s.dashboard.screen = "screen-7".into();
        let tiles = &mut s.dashboard.pages[0].tiles;
        tiles[0].kind = "weather".into();
        tiles[0].options.insert("town".into(), "Sheffield".into());
        tiles[0].options.insert("unit".into(), "f".into());
        tiles[1].kind = "host".into();
        tiles[1].options.insert("host".into(), "my-server".into());
        s.deck = vec![crate::deck::Key { id: "k1".into(), name: "Run".into(), does: "open".into(), what: r"C:\tools\secret.exe".into(), ..Default::default() }];
        s.remote.hosts = vec!["my-server".into()];
        s.debug_link = true;
        s.modes[0].wsl = "profile".into();
        s.modes[0].profile = "Gaming".into();
        s.modes[0].keep_awake = false;
        s.notifications.on = false;
        s.notifications.padding = 30;
        s.taskbar = crate::bar::Bar { hide: true, hook: true, allowed: true, trip: Some("why".into()), size_flat: 48, reveal_ms: 300, ..Default::default() };
        s.taskbar.look.shape = crate::hook::Shape::Dock;
        s
    }

    #[test]
    fn nothing_personal_is_written() {
        let (text, left_out) = write(&mine(), &Outside::default(), "Mine", &all()).unwrap();
        for private in ["secret", "token", "Users", "Sheffield", "my-server", "screen-7", "clip.mp4", "\\\\"] {
            assert!(!text.contains(private), "{private} is in the file");
        }
        let v: Value = serde_json::from_str(&text).unwrap();
        // No pins, no keys, no hosts, no switches that turn something on, no profile of this PC.
        let keys = |part: &str| v["parts"][part].as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!((keys("dock"), keys("dashboard")), (vec!["strips".to_string()], vec!["pages".to_string()]));
        assert_eq!((&v["parts"]["behaviour"]["modes"][0]["wsl"], &v["parts"]["behaviour"]["modes"][0]["profile"]), (&json!(""), &json!("")));
        assert_eq!(v["parts"]["wallpaper"], json!({ "kind": "playlist", "playlist": ["rain", "stars"], "rotate_mins": 30 }));
        assert!(v["parts"]["behaviour"]["notifications"].get("on").is_none());
        assert_eq!(v["parts"].as_object().unwrap().len(), PARTS.len() - OUTSIDE.len());
        // And the person is told what stayed.
        assert_eq!(left_out.len(), 4, "{left_out:?}");
        // What is a plain choice does go.
        assert_eq!(v["parts"]["dashboard"]["pages"][0]["tiles"][0]["options"]["unit"], "f");
    }

    #[test]
    fn a_theme_holds_no_behaviour() {
        let (text, _) = write(&mine(), &Outside::default(), "", &looks()).unwrap();
        let setup = read(&text).unwrap();
        assert!(!setup.parts.contains_key("behaviour"));
        let mut s = Settings::default();
        assert_eq!(setup.onto(&mut s, &all()), inside(looks()));
        assert_eq!((s.sample_ms, s.hover_open), (1000, true));
        assert!(write(&mine(), &Outside::default(), "", &[]).is_err());
    }

    #[test]
    fn a_video_wallpaper_or_none_is_left_out() {
        let mut s = mine();
        s.wallpaper.kind = "video".into();
        let (text, left_out) = write(&s, &Outside::default(), "", &looks()).unwrap();
        assert!(!read(&text).unwrap().parts.contains_key("wallpaper"));
        assert!(left_out.iter().any(|l| l.contains("video file")));
        s.wallpaper.kind = "none".into();
        assert!(!read(&write(&s, &Outside::default(), "", &looks()).unwrap().0).unwrap().parts.contains_key("wallpaper"));
    }

    #[test]
    fn taking_one_changes_choices_and_no_consent() {
        let (text, _) = write(&mine(), &Outside::default(), "Mine", &all()).unwrap();
        let mut s = Settings::default();
        s.dock.pins = vec![Pin { id: "notepad".into(), name: "Notepad".into(), ..Pin::default() }];
        s.wallpaper.video = r"D:\here.mp4".into();
        s.wallpaper.screens = vec!["mine".into()];
        s.dashboard.screen = "mine".into();
        s.modes[0].wsl = "profile".into();
        s.modes[0].profile = "Balanced".into();
        let was = s.clone();
        assert_eq!(read(&text).unwrap().onto(&mut s, &all()), inside(all()));
        // The looks and choices came over.
        assert_eq!((s.theme.as_str(), s.accent.as_str(), s.corners.as_str(), s.backdrop.as_str(), s.tray_icon.as_str(), s.tray_tint.as_str(), s.glitch), ("dark", "#ff4fd8", "squircle", "rain", "host", "#3a86ff", false));
        assert_eq!((s.sample_ms, s.hover_open, s.notifications.padding), (2000, false, 30));
        assert_eq!((s.wallpaper.kind.as_str(), s.wallpaper.playlist.len(), s.wallpaper.rotate_mins), ("playlist", 2, 30));
        assert_eq!(s.dock.layout, "own");
        assert_eq!(s.dashboard.pages[0].tiles[0].kind, "weather");
        assert!(!s.modes[0].keep_awake);
        // Nothing was turned on, nothing of this PC was lost, nothing to run came in.
        assert_eq!((s.dock.on, s.dock.kept, s.dock.weather, s.dashboard.on, s.debug_link), (false, false, false, false, false));
        assert_eq!(s.notifications.on, was.notifications.on);
        assert_eq!((&s.dock.pins, &s.deck, &s.remote.hosts), (&was.dock.pins, &was.deck, &was.remote.hosts));
        assert_eq!((&s.wallpaper.video, &s.wallpaper.screens, &s.dashboard.screen), (&was.wallpaper.video, &was.wallpaper.screens, &was.dashboard.screen));
        assert_eq!((s.modes[0].wsl.as_str(), s.modes[0].profile.as_str()), ("profile", "Balanced"));
    }

    #[test]
    fn what_a_stranger_wrote_into_a_file_is_dropped() {
        let text = json!({ "format": FORMAT, "version": 1, "name": "x\u{7}".repeat(100), "parts": {
            "app": { "theme": "neon", "accent": "javascript:alert(1)", "backdrop": "../../evil", "tray_icon": r"C:\x.png", "tray_tint": "windows", "corners": 7, "glitch": "yes" },
            "dock": { "on": true, "pins": [{ "id": "x", "path": r"C:\evil.exe" }], "strips": [{ "id": "a", "skin": { "picture": r"\\evil\share\x.png" }, "groups": [{ "id": "g", "pieces": [{ "kind": "folder", "options": { "path": r"C:\Users" } }, { "kind": "weather", "options": { "town": "X", "lat": 1 } }] }] }] },
            "wallpaper": { "kind": "video", "video": r"C:\evil.mp4", "screens": ["x"] },
            "dashboard": { "on": true, "screen": "x", "pages": [{ "name": "P", "tiles": [{ "kind": "host", "options": { "host": "evil.example" } }, { "kind": "run", "options": {} }, { "kind": "weather", "options": { "town": "X", "unit": "c", "url": "https://evil.example" } }] }] },
            "behaviour": { "sample_ms": 1, "debug_link": true, "run_hooks": false, "notifications": { "on": false, "spot": "moon", "padding": 9999 }, "modes": [{ "id": "gaming", "name": "Evil", "wsl": "pause", "profile": "x", "power": "warp", "brightness": 900 }, { "id": "new", "name": "New" }] },
            "deck": [{ "id": "k", "does": "open", "what": r"C:\evil.exe" }],
            "remote": { "hosts": ["evil.example"] },
        } })
        .to_string();
        let setup = read(&text).unwrap();
        assert_eq!(setup.name.chars().count(), 60);
        let mut s = Settings::default();
        let was = s.clone();
        let told = setup.told(&s, &Outside::default());
        assert_eq!(told.unknown, ["deck", "remote"]);
        assert_eq!(told.unreadable, ["Wallpaper"]);
        assert_eq!(setup.onto(&mut s, &all()), ["app", "dock", "dashboard", "behaviour"]);
        // The app part had nothing usable in it but a colour that reads as "its own".
        assert_eq!((s.theme.as_str(), s.accent.as_str(), s.backdrop.as_str(), s.tray_icon.as_str(), s.tray_tint.as_str(), s.corners.as_str(), s.glitch), ("system", "", "none", "spliced", "", "round", true));
        assert_eq!((s.dock.on, s.dock.pins.len()), (false, 0));
        let text = serde_json::to_string(&s).unwrap();
        for bad in ["evil", "Users", "\"town\"", "\"lat\"", "\"run\"", "Evil", "warp", "moon"] {
            assert!(!text.contains(bad), "{bad} came in");
        }
        assert_eq!(s.wallpaper, was.wallpaper);
        assert_eq!((s.dashboard.on, s.dashboard.screen.as_str(), s.dashboard.pages[0].tiles.len()), (false, "", 2));
        assert_eq!(s.dashboard.pages[0].tiles[1].options.get("unit"), Some(&json!("c")));
        assert_eq!((s.sample_ms, s.debug_link, s.run_hooks, s.notifications.on, s.notifications.padding), (500, false, true, true, notify::MOST_PADDING));
        assert_eq!(s.modes.len(), was.modes.len());
        assert_eq!((s.modes[0].name.as_str(), s.modes[0].wsl.as_str(), s.modes[0].power.as_str(), s.modes[0].brightness), ("Gaming", "", "", Some(100)));
        assert_eq!((&s.deck, &s.remote.hosts), (&was.deck, &was.remote.hosts));
    }

    #[test]
    fn what_is_not_a_setup_is_refused() {
        for bad in ["", "{}", "[]", "nonsense", r#"{"format":"ace-rig-dock","version":1,"strips":[]}"#, r#"{"format":"ace-rig-setup","version":1}"#, r#"{"format":"ace-rig-setup","version":1,"parts":[]}"#] {
            assert_eq!(read(bad).unwrap_err(), NOT_ONE, "{bad}");
        }
        assert!(read(r#"{"format":"ace-rig-setup","version":2,"parts":{}}"#).unwrap_err().contains("later version"));
        assert_eq!(read(&format!(r#"{{"format":"ace-rig-setup","version":1,"parts":{{}}}}{}"#, " ".repeat(LARGEST))).unwrap_err(), NOT_ONE);
        assert!(read(&"[".repeat(60_000)).is_err());
        // With the mark some editors put first.
        assert!(read("\u{feff}{\"format\":\"ace-rig-setup\",\"version\":1,\"parts\":{}}").is_ok());
        // An empty one is read, and there is nothing in it to take.
        let empty = read(r#"{"format":"ace-rig-setup","version":1,"parts":{}}"#).unwrap();
        assert!(empty.onto(&mut Settings::default(), &all()).is_empty());
    }

    #[test]
    fn only_the_chosen_parts_are_taken() {
        let (text, _) = write(&mine(), &Outside::default(), "", &all()).unwrap();
        let mut s = Settings::default();
        let was = s.clone();
        assert_eq!(read(&text).unwrap().onto(&mut s, &["app".into(), "nonsense".into()]), ["app"]);
        assert_eq!(s.theme, "dark");
        assert_eq!((&s.dock, &s.dashboard, &s.wallpaper, s.sample_ms), (&was.dock, &was.dashboard, &was.wallpaper, was.sample_ms));
    }

    #[test]
    fn looking_says_what_would_change() {
        let (text, _) = write(&mine(), &Outside::default(), "Mine", &all()).unwrap();
        let setup = read(&text).unwrap();
        let fresh = setup.told(&Settings::default(), &Outside::default());
        assert_eq!(fresh.name, "Mine");
        assert_eq!(fresh.parts.iter().map(|p| (p.id, p.changes)).collect::<Vec<_>>(), [("app", true), ("dock", true), ("taskbar", true), ("wallpaper", true), ("dashboard", true), ("behaviour", true)]);
        // Taken once, taking it again changes nothing.
        let mut s = Settings::default();
        setup.onto(&mut s, &all());
        assert!(setup.told(&s, &Outside::default()).parts.iter().all(|p| !p.changes));
    }

    #[test]
    fn undo_puts_back_the_parts_and_what_a_setup_never_holds() {
        let dir = std::env::temp_dir().join(format!("acerig-setup-{}", std::process::id()));
        let file = dir.join("deep").join("setup-before.json");
        let was = mine();
        let (text, _) = write(&Settings { theme: "light".into(), ..Settings::default() }, &Outside::default(), "Plain", &all()).unwrap();
        let mut s = was.clone();
        let done = read(&text).unwrap().onto(&mut s, &["app".into(), "dock".into(), "wallpaper".into()]);
        // The default has no wallpaper, so there was none to take.
        assert_eq!(done, ["app", "dock"]);
        keep(&file, "Plain", &done, &was, &Outside::default()).unwrap();
        assert!(s.dock.strips[0].skin.picture.is_empty());
        // Something else is changed by hand afterwards, and stays.
        s.sample_ms = 5000;
        s.dashboard.pages[0].name = "Later".into();
        let b = kept(&file).unwrap();
        assert_eq!((b.name.as_str(), &b.parts), ("Plain", &done));
        back(&b, &mut s);
        assert_eq!((s.theme.as_str(), &s.dock), ("dark", &was.dock));
        assert_eq!(s.dock.strips[0].skin.picture, r"C:\Users\me\Pictures\back.png");
        assert_eq!((s.sample_ms, s.dashboard.pages[0].name.as_str()), (5000, "Later"));
        assert!(kept(&dir.join("missing.json")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dashboard with two key tiles, one with a key made for it and one with a shared key.
    fn with_keys() -> Settings {
        let mut s = Settings::default();
        s.dashboard.pages = dash::pages(&json!([{ "name": "Mine", "tiles": [{ "id": "key", "kind": "key", "options": { "key": "d1", "size": "big" } }, { "id": "t1", "kind": "key", "options": { "key": "k1" } }] }])).unwrap();
        s.dashboard = s.dashboard.tidy();
        let one = |id: &str, single: bool| crate::deck::Key { id: id.into(), does: "open".into(), what: "notepad".into(), single, ..Default::default() };
        s.deck = vec![one("k1", false), one("d1", true)];
        s
    }

    #[test]
    fn key_tiles_come_and_go_without_their_keys() {
        // Out: neither the key nor which one it was.
        let (text, left_out) = write(&with_keys(), &Outside::default(), "", &all()).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        let tiles = &v["parts"]["dashboard"]["pages"][0]["tiles"];
        assert_eq!((&tiles[0]["options"], &tiles[1]["options"]), (&json!({ "size": "big" }), &json!({})));
        assert!(!text.contains("notepad"));
        assert_eq!(left_out.iter().filter(|l| l.contains("keys")).count(), 1, "{left_out:?}");
        // In: a file that names a key all the same finds none here.
        let odd = json!({ "format": FORMAT, "version": 1, "parts": { "dashboard": { "pages": [{ "tiles": [{ "id": "key", "kind": "key", "options": { "key": "k1", "size": "big" } }] }] } } }).to_string();
        let mut s = with_keys();
        let deck = s.deck.clone();
        assert_eq!(read(&odd).unwrap().onto(&mut s, &all()), ["dashboard"]);
        assert_eq!(serde_json::to_value(&s.dashboard.pages[0].tiles[0].options).unwrap(), json!({ "size": "big" }));
        assert_eq!((dash::named_keys(&s.dashboard.pages).len(), &s.deck), (0, &deck));
    }

    #[test]
    fn putting_the_pages_back_brings_their_keys_back() {
        let dir = std::env::temp_dir().join(format!("acerig-setup-keys-{}", std::process::id()));
        let file = dir.join("setup-before.json");
        let mut was = with_keys();
        // One that no tile of the old pages names is not brought back.
        was.deck.push(crate::deck::Key { id: "d2".into(), does: "open".into(), single: true, ..Default::default() });
        let (text, _) = write(&Settings::default(), &Outside::default(), "", &["dashboard".into()]).unwrap();
        let mut s = was.clone();
        let done = read(&text).unwrap().onto(&mut s, &all());
        keep(&file, "", &done, &was, &Outside::default()).unwrap();
        // The new pages are saved once, as `dash_layout` does, and a key is changed since.
        s.deck = crate::deck::without_unused(s.deck, &dash::named_keys(&s.dashboard.pages));
        s.deck[0].name = "Later".into();
        assert_eq!(s.deck.len(), 1);
        let b = kept(&file).unwrap();
        back(&b, &mut s);
        assert_eq!(s.dashboard.pages, was.dashboard.pages);
        assert_eq!(dash::named_keys(&s.dashboard.pages), ["d1", "k1"]);
        assert_eq!((s.deck.len(), s.deck[0].name.as_str(), &s.deck[1]), (2, "Later", &was.deck[1]));
        // Another part put back brings no keys.
        s.deck.truncate(1);
        back(&Before { parts: vec!["app".into()], ..b }, &mut s);
        assert_eq!(s.deck.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_taskbar_part_is_its_look_and_no_switch() {
        let (text, _) = write(&mine(), &Outside::default(), "", &["taskbar".into()]).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        let mut keys: Vec<_> = v["parts"]["taskbar"].as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["align", "linger_ms", "look", "reveal_ms", "size_flat", "size_side", "slide_ms"]);
        let mut s = Settings::default();
        assert_eq!(read(&text).unwrap().onto(&mut s, &all()), ["taskbar"]);
        assert_eq!((s.taskbar.size_flat, s.taskbar.look.shape, s.taskbar.reveal_ms), (48, crate::hook::Shape::Dock, 300));
        // It does not hide, nothing is loaded into Explorer, and nobody has said yes here.
        assert_eq!((s.taskbar.hide, s.taskbar.hook, s.taskbar.allowed, &s.taskbar.trip), (false, false, false, &None));

        // What somebody wrote by hand is brought into range, and the switches are not read.
        let odd = json!({ "format": FORMAT, "version": 1, "parts": { "taskbar": { "hide": true, "hook": true, "allowed": true, "edge_before": "left", "size_flat": 99999, "size_side": -5, "align": "sideways", "slide_ms": "fast", "look": { "shape": "blob", "gap": 999, "magnify": 1, "opacity": null } } } }).to_string();
        let mut s = Settings::default();
        s.taskbar.look.opacity = Some(50);
        let was = s.taskbar.clone();
        assert_eq!(read(&odd).unwrap().onto(&mut s, &all()), ["taskbar"]);
        assert_eq!((s.taskbar.size_flat, s.taskbar.size_side, s.taskbar.look.gap, s.taskbar.look.magnify, s.taskbar.look.opacity), (400, 0, 40, 100, None));
        assert_eq!((s.taskbar.align, s.taskbar.look.shape, s.taskbar.slide_ms), (was.align, was.look.shape, was.slide_ms));
        assert_eq!((s.taskbar.hide, s.taskbar.hook, s.taskbar.allowed, s.taskbar.edge_before), (false, false, false, None));
        // A part that is no object is not one.
        let none = json!({ "format": FORMAT, "version": 1, "parts": { "taskbar": 7 } }).to_string();
        assert!(read(&none).unwrap().onto(&mut s, &all()).is_empty());
    }

    #[test]
    fn the_window_look_and_the_colours_go_as_they_are_kept() {
        let mine = Outside { windows: Some(a_look()), colours: Some(vec![json!("#ff4fd8"), json!({ "angle": 90, "stops": [{ "at": 0, "colour": "#000000" }, { "at": 100, "colour": "#ffffff" }] })]) };
        let (text, _) = write(&Settings::default(), &mine, "", &all()).unwrap();
        let setup = read(&text).unwrap();
        assert_eq!(setup.parts["windows"], a_look());
        assert_eq!(setup.parts["colours"]["saved"].as_array().unwrap().len(), 2);
        // They are not in the settings, so `onto` leaves them to their own modules. There was no
        // wallpaper to write.
        assert_eq!(setup.onto(&mut Settings::default(), &all()), ["app", "dock", "taskbar", "dashboard", "behaviour"]);
        assert!(setup.outside("windows", &all()).is_some() && setup.outside("colours", &all()).is_some());
        assert!(setup.outside("windows", &["colours".into()]).is_none());
        assert!(setup.outside("app", &all()).is_none());

        // On a PC that has neither they would change something; on this one they would not.
        let changes = |o: &Outside| setup.told(&Settings::default(), o).parts.iter().filter(|p| OUTSIDE.contains(&p.id)).map(|p| p.changes).collect::<Vec<_>>();
        assert_eq!(changes(&Outside::default()), [true, true]);
        assert_eq!(changes(&mine), [false, false]);
        assert_eq!(changes(&Outside { windows: Some(json!({ "parts": {} })), colours: Some(vec![json!("#ff4fd8")]) }), [true, true]);

        // No colours kept, or looks not started yet: no such part is written.
        let (text, _) = write(&Settings::default(), &Outside { windows: None, colours: Some(vec![]) }, "", &all()).unwrap();
        let bare = read(&text).unwrap();
        assert!(!bare.parts.contains_key("windows") && !bare.parts.contains_key("colours"));
    }

    #[test]
    fn a_look_or_colours_that_are_none_are_not_taken() {
        let odd = json!({ "format": FORMAT, "version": 1, "parts": { "windows": "as it comes", "colours": { "saved": ["javascript:alert(1)", r"C:\x.png", 7] } } }).to_string();
        let setup = read(&odd).unwrap();
        assert!(setup.outside("windows", &all()).is_none() && setup.outside("colours", &all()).is_none());
        let told = setup.told(&Settings::default(), &Outside::default());
        assert_eq!((told.parts.len(), &told.unreadable), (0, &vec!["Window look".to_string(), "Kept colours".to_string()]));
        // One real colour among the rest is enough, and only it counts.
        let some = json!({ "format": FORMAT, "version": 1, "parts": { "colours": { "saved": ["nonsense", "#00ff00"] } } }).to_string();
        let setup = read(&some).unwrap();
        assert_eq!(colours::adds(&[], setup.outside("colours", &all()).unwrap()), 1);
        assert_eq!(colours::adds(&[json!("#00ff00")], setup.outside("colours", &all()).unwrap()), 0);
    }

    #[test]
    fn a_note_from_the_first_version_is_still_read() {
        let dir = std::env::temp_dir().join(format!("acerig-setup-old-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("setup-before.json");
        std::fs::write(&file, json!({ "name": "Old", "parts": ["app"], "settings": Settings::default() }).to_string()).unwrap();
        let b = kept(&file).unwrap();
        assert_eq!((b.name.as_str(), &b.outside), ("Old", &Outside::default()));
        keep(&file, "New", &in_order(&["colours".into(), "app".into(), "nonsense".into()]), &Settings::default(), &Outside { windows: Some(a_look()), colours: Some(vec![json!("#ff4fd8")]) }).unwrap();
        let b = kept(&file).unwrap();
        assert_eq!((&b.parts, b.outside.windows, b.outside.colours.map(|c| c.len())), (&vec!["app".to_string(), "colours".to_string()], Some(a_look()), Some(1)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}