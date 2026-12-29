//! Tools for the window in front: keep it on top, arrange it, make it see-through, mark it
//! with a border, dim the rest and mute its app.
//!
//! Everything is off until it is turned on. Nothing is loaded into other programs: windows are
//! moved with the ordinary calls, and the border, the dimming and the "on top" mark are
//! windows of Ace Rig's own that clicks pass through. What a tool did to a window is undone
//! when the tool is turned off and when Ace Rig quits.

use crate::controls::{Control, Kind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// (left, top, right, bottom) in screen pixels.
pub type Rect = (i32, i32, i32, i32);

/// id, name, help. Each is a switch of its own.
const TOOLS: [(&str, &str, &str); 7] = [
    ("pin", "Keep windows on top", "A pin at the top of the window shows it is staying above the others."),
    ("snap", "Arrange windows", "Layouts Windows does not have. Turning this off puts windows back unless you have moved them since."),
    ("opacity", "See-through windows", "Fades the window in front in steps, down to a fifth."),
    ("mute", "Mute the app in front", "Silences one app and leaves the rest playing."),
    ("border", "Border on the active window", "In your Windows accent colour. Not shown on maximised windows or over full-screen games. An outline chosen under Style takes its place."),
    ("dim", "Dim everything else", "Darkens whatever is behind the active window. Not shown over full-screen games."),
    ("screens", "Screen brightness", "Shortcuts for all screens together, also during a game. The sliders are under Quick switches."),
];

/// id, the tool it belongs to, name. These are what a shortcut or a menu can run.
const ACTIONS: [(&str, &str, &str); 18] = [
    ("pin", "pin", "Keep on top, or stop"),
    ("left_third", "snap", "Left third"),
    ("middle_third", "snap", "Middle third"),
    ("right_third", "snap", "Right third"),
    ("left_two_thirds", "snap", "Left two thirds"),
    ("right_two_thirds", "snap", "Right two thirds"),
    ("centre", "snap", "Centre"),
    ("top_left", "snap", "Top left quarter"),
    ("top_right", "snap", "Top right quarter"),
    ("bottom_left", "snap", "Bottom left quarter"),
    ("bottom_right", "snap", "Bottom right quarter"),
    ("next_monitor", "snap", "Move to the next screen"),
    ("restore", "snap", "Back to the earlier size"),
    ("fainter", "opacity", "More see-through"),
    ("clearer", "opacity", "Less see-through"),
    ("mute", "mute", "Mute the app, or unmute"),
    ("brighter", "screens", "Brighter"),
    ("darker", "screens", "Darker"),
];
const KEY: &str = "key:";
/// A window never fades below this, so it cannot be lost.
const FAINTEST: u32 = 20;

fn tool_of(action: &str) -> Option<&'static str> {
    ACTIONS.iter().find(|a| a.0 == action).map(|a| a.1)
}

fn tool_name(tool: &str) -> &'static str {
    TOOLS.iter().find(|t| t.0 == tool).map_or("", |t| t.1)
}

// ---------- saved choices ----------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    /// The tools that are on.
    on: BTreeSet<String>,
    /// A shortcut for each action that has one.
    keys: BTreeMap<String, String>,
    gap: u32,
    opacity_step: u32,
    border_width: u32,
    border_glow: bool,
    dim_amount: u32,
    /// Whether the window a dialog belongs to stays lit with it.
    dim_family: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { on: BTreeSet::new(), keys: BTreeMap::new(), gap: 8, opacity_step: 10, border_width: 3, border_glow: true, dim_amount: 30, dim_family: true }
    }
}

/// id, tool, name, help, lowest, highest, step, unit.
type Range = (&'static str, &'static str, &'static str, &'static str, u32, u32, u32, &'static str);
const RANGES: [Range; 4] = [
    ("gap", "snap", "Space around windows", "Between arranged windows and at the screen's edges.", 0, 40, 1, "px"),
    ("opacity_step", "opacity", "Size of each step", "How much one press changes.", 5, 40, 5, "%"),
    ("border_width", "border", "Border thickness", "", 1, 8, 1, "px"),
    ("dim_amount", "dim", "How dark", "", 10, 80, 5, "%"),
];

impl Config {
    fn number(&mut self, id: &str) -> Option<&mut u32> {
        match id {
            "gap" => Some(&mut self.gap),
            "opacity_step" => Some(&mut self.opacity_step),
            "border_width" => Some(&mut self.border_width),
            "dim_amount" => Some(&mut self.dim_amount),
            _ => None,
        }
    }

    /// Drops what a hand-edited or damaged file could hold.
    fn clean(mut self) -> Self {
        self.on.retain(|t| TOOLS.iter().any(|x| x.0 == t));
        let mut seen = BTreeSet::new();
        let keys = std::mem::take(&mut self.keys);
        self.keys = keys.into_iter().filter(|(a, _)| tool_of(a).is_some()).filter_map(|(a, k)| Some((a, Keys::parse(&k).ok()?))).filter(|(_, k)| seen.insert((k.mods, k.vk))).map(|(a, k)| (a, k.text)).collect();
        for r in RANGES {
            if let Some(n) = self.number(r.0) {
                *n = (*n).clamp(r.4, r.5);
            }
        }
        self
    }

    fn has(&self, tool: &str) -> bool {
        self.on.contains(tool)
    }

    /// The shortcuts that should be working: those of the tools that are on.
    fn live_keys(&self) -> BTreeMap<String, Keys> {
        self.keys.iter().filter(|(a, _)| tool_of(a).is_some_and(|t| self.has(t))).filter_map(|(a, k)| Some((a.clone(), Keys::parse(k).ok()?))).collect()
    }

    /// Applies a change from a window.
    fn change(&mut self, id: &str, value: &Value) -> Result<(), String> {
        let on = || value.as_bool().ok_or("This setting is either on or off.".to_string());
        if TOOLS.iter().any(|t| t.0 == id) {
            if on()? {
                self.on.insert(id.into());
            } else {
                self.on.remove(id);
            }
        } else if id == "border_glow" {
            self.border_glow = on()?;
        } else if id == "dim_family" {
            self.dim_family = on()?;
        } else if let Some(r) = RANGES.iter().find(|r| r.0 == id) {
            let v = value.as_f64().filter(|v| v.is_finite()).ok_or("This setting is a number.")?;
            *self.number(id).ok_or("unknown setting")? = v.round().clamp(r.4 as f64, r.5 as f64) as u32;
        } else if let Some((action, tool, _)) = id.strip_prefix(KEY).and_then(|a| ACTIONS.iter().find(|x| x.0 == a)) {
            let text = value.as_str().ok_or("A shortcut is text such as Win+Alt+T.")?.trim();
            if text.is_empty() {
                self.keys.remove(*action);
                return Ok(());
            }
            let keys = Keys::parse(text)?;
            let clash = self.keys.iter().find(|(a, k)| a != action && Keys::parse(k).is_ok_and(|k| (k.mods, k.vk) == (keys.mods, keys.vk)));
            if let Some((other, _)) = clash {
                let name = ACTIONS.iter().find(|a| a.0 == other).map_or(other.as_str(), |a| a.2);
                return Err(format!("{} is already used for \"{name}\".", keys.text));
            }
            self.keys.insert(action.to_string(), keys.text);
            // A shortcut that does nothing until a second switch is found would only confuse.
            self.on.insert(tool.to_string());
        } else {
            return Err(format!("unknown setting: {id}"));
        }
        Ok(())
    }

    /// `problems` says why a saved shortcut is not working, by action.
    fn board(&self, problems: &BTreeMap<String, String>) -> Vec<Control> {
        let plain = Config::default();
        let mut out = Vec::new();
        for (tool, name, help) in TOOLS {
            let mut add = |id: String, label: &str, help: String, kind: Kind, value: Value, default: Value| {
                out.push(Control { id, label: label.into(), help, group: name.into(), kind, value, default, locked: None, confirm: false, needs: String::new() })
            };
            add(tool.into(), name, help.into(), Kind::Toggle, json!(self.has(tool)), json!(false));
            for (action, _, label) in ACTIONS.iter().filter(|a| a.1 == tool) {
                let help = problems.get(*action).map(|p| format!("Not working: {p}")).unwrap_or_default();
                add(format!("{KEY}{action}"), label, help, Kind::Hotkey, json!(self.keys.get(*action).cloned().unwrap_or_default()), json!(""));
            }
            for r in RANGES.iter().filter(|r| r.1 == tool) {
                let kind = Kind::Range { min: r.4 as f64, max: r.5 as f64, step: r.6 as f64, unit: r.7.into() };
                add(r.0.into(), r.2, r.3.into(), kind, json!(self.clone().number(r.0).copied()), json!(plain.clone().number(r.0).copied()));
            }
            if tool == "border" {
                add("border_glow".into(), "Glow", "A soft edge around the border.".into(), Kind::Toggle, json!(self.border_glow), json!(plain.border_glow));
            }
            if tool == "dim" {
                add("dim_family".into(), "Keep the window behind a dialog lit", "Such as the app you are choosing a file for.".into(), Kind::Toggle, json!(self.dim_family), json!(plain.dim_family));
            }
        }
        out
    }
}

// ---------- shortcuts ----------

const ALT: u32 = 1;
const CTRL: u32 = 2;
const SHIFT: u32 = 4;
const WIN: u32 = 8;

/// A shortcut, with its text written one way whatever the user typed.
#[derive(Clone, Debug, PartialEq)]
struct Keys {
    mods: u32,
    vk: u32,
    text: String,
}

/// Names for the keys that are not a letter, a digit or F1 to F24.
const NAMED: [(&str, u32); 32] = [
    ("Space", 0x20), ("PageUp", 0x21), ("PageDown", 0x22), ("End", 0x23), ("Home", 0x24), ("Left", 0x25), ("Up", 0x26), ("Right", 0x27), ("Down", 0x28),
    ("Insert", 0x2D), ("Delete", 0x2E), ("Tab", 0x09), ("Enter", 0x0D), ("Backspace", 0x08),
    ("Num0", 0x60), ("Num1", 0x61), ("Num2", 0x62), ("Num3", 0x63), ("Num4", 0x64), ("Num5", 0x65), ("Num6", 0x66), ("Num7", 0x67), ("Num8", 0x68), ("Num9", 0x69),
    ("NumMultiply", 0x6A), ("NumAdd", 0x6B), ("NumSubtract", 0x6D), ("NumDecimal", 0x6E), ("NumDivide", 0x6F),
    ("Comma", 0xBC), ("Minus", 0xBD), ("Period", 0xBE),
];

/// The same keys by what is printed on them.
const SIGNS: [(&str, &str); 3] = [(",", "Comma"), ("-", "Minus"), (".", "Period")];

/// Combinations Windows acts on itself, or that people would miss.
const TAKEN: [&str; 9] = ["Win+L", "Ctrl+Alt+Delete", "Ctrl+Shift+Win+B", "Win+Tab", "Alt+Shift+Tab", "Ctrl+Alt+Tab", "Win+G", "Win+D", "Win+E"];

impl Keys {
    fn parse(text: &str) -> Result<Keys, String> {
        let (mut mods, mut key) = (0, None);
        for part in text.split('+').map(str::trim) {
            let m = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => CTRL,
                "alt" => ALT,
                "shift" => SHIFT,
                "win" | "windows" | "super" | "meta" => WIN,
                _ => 0,
            };
            if m != 0 {
                mods |= m;
            } else if key.replace(Self::key(part).ok_or_else(|| format!("\"{part}\" is not a key a shortcut can use."))?).is_some() {
                return Err("A shortcut has one key, held with Ctrl, Alt, Shift or Win.".into());
            }
        }
        let (vk, name) = key.ok_or("Add a key as well, for example Win+Alt+T.")?;
        // On its own, or with one of the usual keys, it would take typing or an everyday
        // shortcut such as Ctrl+C away from every program. F13 to F24 are on no usual keyboard.
        if mods & WIN != 0 || mods.count_ones() >= 2 || (0x7C..=0x87).contains(&vk) {
            let mut text = String::new();
            for (m, n) in [(CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+"), (WIN, "Win+")] {
                if mods & m != 0 {
                    text += n;
                }
            }
            text += &name;
            if TAKEN.iter().any(|t| Self::same(t, mods, &name)) {
                return Err(format!("Windows uses {text} itself."));
            }
            Ok(Keys { mods, vk, text })
        } else {
            Err("Use the Win key, or two of Ctrl, Alt and Shift, so it does not get in the way of typing or other programs' shortcuts.".into())
        }
    }

    fn same(taken: &str, mods: u32, name: &str) -> bool {
        let m = taken.split('+').fold(0, |m, p| m | match p { "Ctrl" => CTRL, "Alt" => ALT, "Shift" => SHIFT, "Win" => WIN, _ => 0 });
        m == mods && taken.rsplit('+').next() == Some(name)
    }

    fn key(name: &str) -> Option<(u32, String)> {
        let up = name.to_ascii_uppercase();
        if up.len() == 1 && up.as_bytes()[0].is_ascii_alphanumeric() {
            return Some((up.as_bytes()[0] as u32, up));
        }
        if let Some(n) = up.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)) {
            return Some((0x6F + n, format!("F{n}")));
        }
        let name = SIGNS.iter().find(|s| s.0 == name).map_or(name, |s| s.1);
        NAMED.iter().find(|k| k.0.eq_ignore_ascii_case(name)).map(|k| (k.1, k.0.to_string()))
    }
}

// ---------- layouts ----------

/// The part of a length taken by `span` of `n` equal pieces from the `i`th, with `gap` between
/// pieces and at both ends.
fn slot(len: i32, gap: i32, i: i32, span: i32, n: i32) -> (i32, i32) {
    let room = (len - gap * (n + 1)).max(n);
    let at = |k: i32| room * k / n + gap * (k + 1);
    (at(i), at(i + span) - gap)
}

/// Where an action puts a window on a screen with this free area. Thirds split the longer
/// side, so on an upright screen "left" is the top.
fn layout(action: &str, area: Rect, gap: i32) -> Option<Rect> {
    let (w, h) = (area.2 - area.0, area.3 - area.1);
    let whole = |len| slot(len, gap, 0, 1, 1);
    let third = |i, span| if w >= h { (slot(w, gap, i, span, 3), whole(h)) } else { (whole(w), slot(h, gap, i, span, 3)) };
    let quarter = |x, y| (slot(w, gap, x, 1, 2), slot(h, gap, y, 1, 2));
    let (x, y) = match action {
        "left_third" => third(0, 1),
        "middle_third" => third(1, 1),
        "right_third" => third(2, 1),
        "left_two_thirds" => third(0, 2),
        "right_two_thirds" => third(1, 2),
        "centre" => ((w / 5, w - w / 5), (h / 10, h - h / 10)),
        "top_left" => quarter(0, 0),
        "top_right" => quarter(1, 0),
        "bottom_left" => quarter(0, 1),
        "bottom_right" => quarter(1, 1),
        _ => return None,
    };
    Some((area.0 + x.0, area.1 + y.0, area.0 + x.1, area.1 + y.1))
}

/// The same place and share of the screen on another one.
fn carry(r: Rect, from: Rect, to: Rect) -> Rect {
    let map = |v: i32, a: i32, b: i32, c: i32, d: i32| c + ((v - a) as i64 * (d - c) as i64 / (b - a).max(1) as i64) as i32;
    let (l, t) = (map(r.0, from.0, from.2, to.0, to.2), map(r.1, from.1, from.3, to.1, to.3));
    let (w, h) = (map(r.2, from.0, from.2, to.0, to.2) - l, map(r.3, from.1, from.3, to.1, to.3) - t);
    let (w, h) = (w.min(to.2 - to.0), h.min(to.3 - to.1));
    let (l, t) = (l.clamp(to.0, to.2 - w), t.clamp(to.1, to.3 - h));
    (l, t, l + w, t + h)
}

fn middle_of(size: (i32, i32), r: Rect) -> Rect {
    let (l, t) = (r.0 + (r.2 - r.0 - size.0) / 2, r.1 + (r.3 - r.1 - size.1) / 2);
    (l, t, l + size.0, t + size.1)
}

/// Whether a window fills its screen as a game does. A maximised window can fill it too when
/// the taskbar is hidden, but it still has a title bar.
fn fills_screen(window: Rect, screen: Rect, maximised_with_title: bool) -> bool {
    !maximised_with_title && window.0 <= screen.0 && window.1 <= screen.1 && window.2 >= screen.2 && window.3 >= screen.3
}

// ---------- drawing ----------

/// How far a point is outside a rectangle with round corners. Negative is inside.
fn outside(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (dx, dy) = ((x - w / 2.0).abs() - (w / 2.0 - r), (y - h / 2.0).abs() - (h / 2.0 - r));
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

/// How solid the border is `d` pixels outside the window. The strip sits behind the window,
/// so it reaches a little way in to leave no line of desktop at the round corners.
fn border_at(d: f32, width: f32, glow: f32) -> f32 {
    if d < -3.0 {
        return 0.0;
    }
    let edge = (width + 0.5 - d).clamp(0.0, 1.0);
    let soft = if glow > 0.0 && d > width { (1.0 - (d - width) / glow).clamp(0.0, 1.0).powi(2) * 0.6 } else { 0.0 };
    edge.max(soft)
}

/// The colour `t` of the way from one to another.
fn blend(from: [u8; 3], to: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| (from[i] as f32 + (to[i] as f32 - from[i] as f32) * t + 0.5) as u8)
}

/// One pixel as a layered window wants it: colour already multiplied by how solid it is.
fn pixel(rgb: [u8; 3], a: f32) -> u32 {
    let a = a.clamp(0.0, 1.0);
    let c = |v: u8| (v as f32 * a + 0.5) as u32;
    ((a * 255.0 + 0.5) as u32) << 24 | c(rgb[0]) << 16 | c(rgb[1]) << 8 | c(rgb[2])
}

/// The "on top" mark: a disc in the accent colour with a pin on it.
fn mark(size: i32, rgb: [u8; 3]) -> Vec<u32> {
    let s = size as f32;
    let mut px = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let (x, y) = ((x as f32 + 0.5) / s * 24.0 - 12.0, (y as f32 + 0.5) / s * 24.0 - 12.0);
            let soft = |d: f32| (0.5 - d * s / 24.0).clamp(0.0, 1.0);
            let disc = soft(x.hypot(y) - 11.5);
            let head = soft((x.abs() - 3.0).max((y + 3.0).abs() - 3.5));
            let plate = soft((x.abs() - 5.0).max((y - 1.5).abs() - 1.0));
            let needle = soft((x.abs() - 0.8).max((y - 4.5).abs() - 3.0));
            let pin = head.max(plate).max(needle);
            let blend = |c: u8| (c as f32 + (255.0 - c as f32) * pin) as u8;
            px.push(pixel([blend(rgb[0]), blend(rgb[1]), blend(rgb[2])], disc));
        }
    }
    px
}

// ---------- commands ----------

fn file() -> PathBuf {
    crate::data_dir().join("tools.json")
}

/// Adds a line to Ace Rig's log. Tests keep out of the real one.
pub fn note(text: &str) {
    if !cfg!(test) {
        crate::game::log(&crate::data_dir(), &format!("tools: {text}"));
    }
}

/// Reads a saved file. One that makes no sense is moved aside, never written over. An error
/// means it is still in the way, so nothing may be saved there.
pub fn read_saved<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
    let why = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(format!("{} cannot be read: {e}", path.display())),
        Ok(b) => match serde_json::from_slice(&b) {
            Ok(v) => return Ok(v),
            Err(e) => e,
        },
    };
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let aside = path.with_extension(format!("unreadable-{secs}.json"));
    std::fs::rename(path, &aside).map_err(|e| format!("{} makes no sense ({why}) and could not be moved aside: {e}", path.display()))?;
    note(&format!("{} made no sense ({why}), kept as {}", path.display(), aside.display()));
    Ok(T::default())
}

/// Writes a whole new file, then swaps it in, so a crash never leaves half of one.
pub fn write_saved<T: Serialize>(path: &Path, v: &T) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("The setting could not be saved: {e}");
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let part = path.with_extension("new");
    let mut new = std::fs::File::create(&part).map_err(fail)?;
    std::io::Write::write_all(&mut new, text.as_bytes()).map_err(fail)?;
    // On the disk before it takes the old one's place, or a power cut could leave neither.
    new.sync_all().map_err(fail)?;
    drop(new);
    std::fs::rename(&part, path).map_err(fail)
}

/// The files `read_saved` moved aside for this one.
pub fn unreadable(path: &Path) -> Result<Vec<PathBuf>, String> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_stem()) else { return Ok(Vec::new()) };
    let start = format!("{}.unreadable-", name.to_string_lossy());
    let fail = |e: std::io::Error| format!("{} cannot be read: {e}", folder.display());
    let entries = match std::fs::read_dir(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        r => r.map_err(fail)?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(fail)?;
        if entry.file_name().to_string_lossy().starts_with(&start) {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// Why the choices cannot be saved, if they cannot.
static BLOCKED: Mutex<Option<String>> = Mutex::new(None);

/// The choices in use. None until `start` has read them.
static CONFIG: Mutex<Option<Config>> = Mutex::new(None);

/// What a page is told after a shortcut was used: the action, and why it did not work if so.
#[derive(Serialize, Clone, Debug)]
pub struct Ran {
    action: String,
    error: Option<String>,
}

/// Starts the tools that were left on. Called once.
pub fn start(app: &tauri::AppHandle) {
    let config = match read_saved::<Config>(&file()) {
        Ok(c) => c.clean(),
        Err(e) => {
            note(&format!("{e}"));
            *BLOCKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            Config::default()
        }
    };
    *CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(config.clone());
    let app = app.clone();
    os::start(config, move |action, result| {
        use tauri::Emitter;
        let _ = app.emit("tools", Ran { action: action.into(), error: result.err() });
    });
}

pub use os::{accent, build, buttons_left, dress, dress_trouble, programs, ran_as_guard, voice_apply, voice_programs};

/// Undoes everything the tools did. Safe to call more than once.
pub fn stop() {
    os::stop();
}

fn board() -> Vec<Control> {
    let config = CONFIG.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    config.board(&os::problems())
}

fn set(id: &str, value: &Value) -> Result<(), String> {
    let mut held = CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    let old = held.clone().ok_or("The window tools have not started yet.")?;
    if let Some(why) = BLOCKED.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Err(why);
    }
    let mut new = old.clone();
    new.change(id, value)?;
    // The shortcut has to work before it is saved.
    os::apply(new.clone(), old.clone())?;
    if let Err(e) = write_saved(&file(), &new) {
        let _ = os::apply(old.clone(), old);
        return Err(e);
    }
    *held = Some(new);
    Ok(())
}

fn run(action: &str) -> Result<(), String> {
    let tool = tool_of(action).ok_or_else(|| format!("unknown action: {action}"))?;
    if !CONFIG.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|c| c.has(tool)) {
        return Err(format!("Turn on \"{}\" first.", tool_name(tool)));
    }
    os::run(action)
}

#[tauri::command]
pub async fn tools_board() -> Result<Vec<Control>, String> {
    tauri::async_runtime::spawn_blocking(board).await.map_err(|e| e.to_string())
}

/// Answers with the fresh board.
#[tauri::command]
pub async fn tools_set(id: String, value: Value) -> Result<Vec<Control>, String> {
    tauri::async_runtime::spawn_blocking(move || set(&id, &value).map(|_| board())).await.map_err(|e| e.to_string())?
}

/// Runs an action on the window that was in front before Ace Rig's own.
#[tauri::command]
pub async fn tools_run(action: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || run(&action)).await.map_err(|e| e.to_string())?
}

#[cfg(windows)]
#[path = "windows_tools_os.rs"]
mod os;

#[cfg(not(windows))]
mod os {
    use super::*;
    const NO: &str = "The window tools are only available on Windows.";
    pub fn start(_c: Config, _told: impl Fn(&str, Result<(), String>) + Send + 'static) {}
    pub fn stop() {}
    pub fn problems() -> BTreeMap<String, String> {
        BTreeMap::new()
    }
    pub fn apply(_new: Config, _old: Config) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn run(_action: &str) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn dress(_d: crate::style::Dress, _old: crate::style::Dress) -> Result<(), String> {
        Err(NO.into())
    }
    pub fn dress_trouble() -> Option<String> {
        None
    }
    pub fn build() -> u32 {
        0
    }
    pub fn accent() -> [u8; 3] {
        [0, 0x78, 0xd4]
    }
    pub fn buttons_left() -> Vec<(String, String)> {
        Vec::new()
    }
    pub fn programs() -> Vec<String> {
        Vec::new()
    }
    pub fn ran_as_guard() -> bool {
        false
    }
    pub fn voice_apply(_d: crate::dictate::Dictate) {}
    pub fn voice_programs() -> Vec<String> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_starts_off() {
        let c = Config::default();
        assert!(c.on.is_empty() && c.keys.is_empty() && c.live_keys().is_empty());
        let b = c.board(&BTreeMap::new());
        assert_eq!(b.iter().map(|c| &c.id).collect::<BTreeSet<_>>().len(), b.len());
        assert_eq!(b.len(), TOOLS.len() + ACTIONS.len() + RANGES.len() + 2);
        assert!(b.iter().all(|c| c.value == c.default));
        assert!(ACTIONS.iter().all(|a| TOOLS.iter().any(|t| t.0 == a.1)));
    }

    #[test]
    fn saved_whole_and_unreadable_ones_are_found() {
        let folder = std::env::temp_dir().join(format!("acerig-tools-saved-{}", std::process::id()));
        let file = folder.join("x.json");
        assert_eq!(unreadable(&file), Ok(Vec::new()), "no folder yet");
        for n in [1u32, 2] {
            write_saved(&file, &vec![n; 3]).unwrap();
            assert_eq!(read_saved::<Vec<u32>>(&file), Ok(vec![n; 3]));
        }
        assert!(!file.with_extension("new").exists() && unreadable(&file) == Ok(Vec::new()));
        std::fs::write(&file, b"[1, 2").unwrap();
        assert_eq!(read_saved::<Vec<u32>>(&file), Ok(Vec::new()));
        assert!(!file.exists() && unreadable(&file).unwrap().len() == 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn shortcuts_are_written_one_way() {
        for (typed, text, mods, vk) in [("win + alt+t", "Alt+Win+T", ALT | WIN, 0x54), ("Shift+Ctrl+left", "Ctrl+Shift+Left", CTRL | SHIFT, 0x25), ("F13", "F13", 0, 0x7C), ("Win+Num5", "Win+Num5", WIN, 0x65), ("Ctrl+Alt+f24", "Ctrl+Alt+F24", CTRL | ALT, 0x87), ("Win+Alt+-", "Alt+Win+Minus", ALT | WIN, 0xBD), ("Win+Alt+,", "Alt+Win+Comma", ALT | WIN, 0xBC), ("Win+Alt+.", "Alt+Win+Period", ALT | WIN, 0xBE), ("Win+Alt+NumSubtract", "Alt+Win+NumSubtract", ALT | WIN, 0x6D), ("Win+Alt+numdecimal", "Alt+Win+NumDecimal", ALT | WIN, 0x6E)] {
            assert_eq!(Keys::parse(typed), Ok(Keys { mods, vk, text: text.into() }), "{typed}");
        }
        for bad in ["", "T", "Shift+T", "Ctrl+C", "Alt+F4", "Ctrl+Alt", "Ctrl+Alt+T+U", "Ctrl+Alt+Foo", "Ctrl+Alt+é", "F12", "F25", "Win+L", "Ctrl+Alt+Delete", "Win", "+", "Ctrl+Alt++"] {
            assert!(Keys::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn changes_are_checked() {
        let mut c = Config::default();
        c.change("key:pin", &json!("Win+Alt+T")).unwrap();
        assert!(c.has("pin"), "a shortcut turns its tool on");
        let clash = c.change("key:centre", &json!("alt+win+t")).unwrap_err();
        assert!(clash.contains("Keep on top"), "{clash}");
        c.change("key:pin", &json!("Win+Alt+T")).unwrap();
        c.change("pin", &json!(false)).unwrap();
        assert!(c.live_keys().is_empty() && c.keys.contains_key("pin"), "off, but remembered");
        c.change("key:pin", &json!("")).unwrap();
        assert!(c.keys.is_empty());
        c.change("gap", &json!(999)).unwrap();
        c.change("dim_amount", &json!(-4.2)).unwrap();
        assert_eq!((c.gap, c.dim_amount), (40, 10));
        for (id, v) in [("pin", json!("true")), ("gap", json!("8")), ("key:nope", json!("Win+Alt+T")), ("key:pin", json!(5)), ("nope", json!(true)), ("border_glow", Value::Null)] {
            assert!(c.change(id, &v).is_err(), "{id}");
        }
    }

    #[test]
    fn a_damaged_file_is_cleaned() {
        let c: Config = serde_json::from_str(r#"{"on":["pin","x"],"keys":{"pin":"Ctrl+Alt+P","mute":"alt+ctrl+p","zz":"Win+Alt+Z","centre":"C"},"gap":5000,"border_width":0}"#).unwrap();
        let c = c.clean();
        assert_eq!((c.on.len(), c.keys.len(), c.gap, c.border_width, c.opacity_step), (1, 1, 40, 1, 10));
    }

    #[test]
    fn an_unreadable_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("acerig-tools-{}", std::process::id()));
        let path = dir.join("tools.json");
        assert_eq!(read_saved::<Config>(&path), Ok(Config::default()));
        let c = Config { gap: 21, ..Default::default() };
        write_saved(&path, &c).unwrap();
        write_saved(&path, &c).unwrap();
        assert_eq!(read_saved::<Config>(&path), Ok(c));
        std::fs::write(&path, b"{\"gap\": \xff oops").unwrap();
        assert_eq!(read_saved::<Config>(&path), Ok(Config::default()));
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        assert_eq!(left.len(), 1);
        assert!(left[0].to_string_lossy().contains("tools.unreadable-"));
        assert_eq!(std::fs::read(&left[0]).unwrap(), b"{\"gap\": \xff oops");
        // Something in the way that cannot be read is an error, not an empty file.
        std::fs::create_dir(&path).unwrap();
        assert!(read_saved::<Config>(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn layouts_fill_the_screen_evenly() {
        let area = (100, 0, 2020, 1040);
        let at = |a| layout(a, area, 12).unwrap();
        assert_eq!(at("left_third"), (112, 12, 736, 1028));
        assert_eq!(at("middle_third").0, at("left_third").2 + 12);
        assert_eq!(at("right_third").2, 2020 - 12);
        assert_eq!((at("left_two_thirds").2, at("right_two_thirds").0), (at("middle_third").2, at("middle_third").0));
        assert_eq!((at("top_left").0, at("bottom_right").3), (112, 1028));
        assert_eq!(at("top_right").0, at("top_left").2 + 12);
        assert_eq!(layout("left_third", (0, 0, 1080, 1920), 0), Some((0, 0, 1080, 640)), "an upright screen splits downwards");
        assert_eq!(layout("mute", area, 0), None);
        for a in ACTIONS.iter().filter(|a| a.1 == "snap" && !["next_monitor", "restore"].contains(&a.0)) {
            let r = layout(a.0, area, 40).unwrap();
            assert!(r.0 >= area.0 && r.1 >= area.1 && r.2 <= area.2 && r.3 <= area.3 && r.2 > r.0 && r.3 > r.1, "{}", a.0);
        }
    }

    #[test]
    fn moving_to_another_screen() {
        let (a, b) = ((0, 0, 2000, 1000), (-1000, 200, 0, 800));
        assert_eq!(carry((0, 0, 1000, 1000), a, b), (-1000, 200, -500, 800));
        let r = carry((1900, 900, 2900, 1900), a, b);
        assert!(r.0 >= b.0 && r.1 >= b.1 && r.2 <= b.2 && r.3 <= b.3, "{r:?}");
        assert_eq!(middle_of((100, 50), (0, 0, 300, 150)), (100, 50, 200, 100));
    }

    #[test]
    fn full_screen_or_only_maximised() {
        let s = (0, 0, 2560, 1440);
        assert!(fills_screen(s, s, false));
        assert!(!fills_screen((-8, -8, 2568, 1448), s, true));
        assert!(!fills_screen((0, 0, 2560, 1400), s, false));
    }

    #[test]
    fn the_border_is_outside_and_fades() {
        assert!(outside(50.0, 50.0, 100.0, 100.0, 8.0) < 0.0);
        assert!((outside(103.0, 50.0, 100.0, 100.0, 8.0) - 3.0).abs() < 0.01);
        assert!(outside(0.0, 0.0, 100.0, 100.0, 8.0) > 2.0, "the corner is cut round");
        assert_eq!((border_at(-10.0, 3.0, 12.0), border_at(1.0, 3.0, 0.0), border_at(5.0, 3.0, 0.0)), (0.0, 1.0, 0.0));
        assert!(border_at(5.0, 3.0, 12.0) > border_at(10.0, 3.0, 12.0) && border_at(15.1, 3.0, 12.0) == 0.0);
        assert_eq!(pixel([255, 128, 0], 1.0), 0xffff_8000);
        assert_eq!(pixel([255, 128, 0], 0.0), 0);
        let m = mark(24, [1, 2, 3]);
        assert_eq!((m.len(), m[0]), (576, 0));
        assert_eq!(m[24 * 9 + 12], 0xffff_ffff, "the pin is white");
    }
}
