//! What a dock is made of: strips on a screen edge, made of groups, made of pieces.
//!
//! All of it is data. It may come from the page, the settings file or a layout someone sent, so
//! `Dock::clean` brings every value into range, and one bad entry never loses the rest.

use super::keys::REVEALS;
use crate::colour::{Colour, Fill};
use crate::taskbar::Edge;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// Of a layout as a file.
pub const VERSION: u32 = 1;
/// Of the saved dock. 1 drew only `FIRST`.
const SAVED: u32 = 2;
/// The pieces the first version drew. It kept the others in its layouts without showing them.
const FIRST: [&str; 6] = ["apps", "clock", "tray", "launcher", "spacer", "divider"];
const FORMAT: &str = "ace-rig-dock";
const MOST_STRIPS: usize = 12;
const MOST_GROUPS: usize = 12;
const MOST_PIECES: usize = 40;
const MOST_PINS: usize = 200;
const LONGEST: usize = 260;
/// A layout file is a few KB. Anything much larger is not one.
const LARGEST_FILE: usize = 256 * 1024;

/// A list whose unreadable entries are left out, instead of failing the whole file.
fn each<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(all) => all.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(),
        _ => Vec::new(),
    })
}

/// A value that falls back to its default on its own when it cannot be read.
fn or_default<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_default())
}

pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Dock, D::Error> {
    Ok(serde_json::from_value::<Dock>(Value::deserialize(d)?).unwrap_or_default().clean())
}

/// The saved choices. Off by default: Windows' own taskbar is then as it was.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Dock {
    pub on: bool,
    pub version: u32,
    /// The ready-made layout this started from, or "own".
    pub layout: String,
    #[serde(deserialize_with = "each")]
    pub strips: Vec<Strip>,
    /// The apps that stay on the dock. The same for every layout, and never part of a shared one:
    /// they hold commands to run.
    #[serde(deserialize_with = "each")]
    pub pins: Vec<Pin>,
    /// Windows' taskbar comes into view while Start or search is open, as when it only hides.
    pub taskbar_with_start: bool,
    /// The user has seen the dock and said that it stays. Until then it goes by itself.
    pub kept: bool,
    /// The shortcut that always turns it off, one of `ESCAPES`.
    pub escape: String,
    /// The one that brings all of it out for the keyboard, one of `keys::REVEALS`. "" is none.
    pub reveal: String,
    /// The user has read what the weather sends and to whom, and agreed. Nothing is asked before.
    pub weather: bool,
    /// Towns chosen on the dashboard, for its weather tiles, besides those of the dock's pieces.
    #[serde(deserialize_with = "each")]
    pub dash_towns: Vec<super::towns::Town>,
}

/// How many towns the dashboard keeps of its own.
pub const DASH_TOWNS: usize = 8;

/// Every one with Ctrl, Alt and Shift, and the key's number in Windows. Few programs use these.
pub const ESCAPES: [(&str, u32); 4] = [("Ctrl+Alt+Shift+D", 0x44), ("Ctrl+Alt+Shift+K", 0x4b), ("Ctrl+Alt+Shift+Home", 0x24), ("Ctrl+Alt+Shift+F9", 0x78)];

pub fn escape_key(name: &str) -> u32 {
    ESCAPES.iter().find(|e| e.0 == name).unwrap_or(&ESCAPES[0]).1
}

impl Default for Dock {
    fn default() -> Self {
        Dock { on: false, version: SAVED, layout: "split".into(), strips: preset("split").unwrap_or_default(), pins: Vec::new(), taskbar_with_start: false, kept: false, escape: ESCAPES[0].0.into(), reveal: REVEALS[1].0.into(), weather: false, dash_towns: Vec::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    /// Out of view until its part of the edge is touched.
    #[default]
    Hide,
    /// In view until a window covers its place.
    Cover,
    Always,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Start,
    #[default]
    Center,
    End,
}

/// Which screens a strip is on.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Screens {
    #[default]
    Main,
    Others,
    All,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Strip {
    pub id: String,
    pub name: String,
    pub edge: Edge,
    #[serde(deserialize_with = "or_default")]
    pub screens: Screens,
    /// Pixels at 100% scaling, as all sizes here.
    pub thickness: u32,
    /// Between the strip and its screen edge.
    pub margin: u32,
    /// Kept free at both ends of the edge.
    pub ends: u32,
    /// The background runs along the whole edge instead of only as far as the groups do.
    pub fill: bool,
    /// Between two groups next to each other.
    pub split: u32,
    #[serde(deserialize_with = "or_default")]
    pub show: Show,
    /// Windows maximise beside it. Only for what always shows.
    pub reserve: bool,
    /// Touching any part of the edge brings out every group, not only the one there.
    pub whole_edge: bool,
    /// How large an icon grows under the pointer, in percent. 100 is off.
    pub grow: u32,
    /// How far the growth reaches, in icons to each side, times ten.
    pub reach: u32,
    /// How long an icon takes to grow, in milliseconds. 0 is at once.
    pub grow_in_ms: u32,
    /// And to get small again. Longer, so that a trail follows the pointer.
    pub grow_out_ms: u32,
    pub icon: u32,
    #[serde(deserialize_with = "or_default")]
    pub skin: Skin,
    #[serde(deserialize_with = "each")]
    pub groups: Vec<Group>,
}

impl Default for Strip {
    fn default() -> Self {
        Strip {
            id: String::new(),
            name: String::new(),
            edge: Edge::Bottom,
            screens: Screens::Main,
            thickness: 64,
            margin: 8,
            ends: 8,
            fill: false,
            split: 12,
            show: Show::Hide,
            reserve: false,
            whole_edge: false,
            grow: 100,
            reach: 25,
            grow_in_ms: 90,
            grow_out_ms: 260,
            icon: 44,
            skin: Skin::none(),
            groups: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub place: Place,
    /// Between pieces.
    pub gap: u32,
    /// Between the pieces and the ends of the background.
    pub pad: u32,
    /// None: as its strip.
    #[serde(deserialize_with = "or_default")]
    pub show: Option<Show>,
    #[serde(deserialize_with = "or_default")]
    pub skin: Skin,
    #[serde(deserialize_with = "each")]
    pub pieces: Vec<Piece>,
}

impl Default for Group {
    fn default() -> Self {
        Group { id: String::new(), name: String::new(), place: Place::Center, gap: 6, pad: 8, show: None, skin: Skin::none(), pieces: Vec::new() }
    }
}

/// Everything that can be put in a group: its id, its name, and whether this version draws it.
/// The others are kept in a layout, so that one from a later version is not cut down here.
pub const KINDS: [(&str, &str, bool); 17] = [
    ("apps", "Apps", true),
    ("clock", "Clock", true),
    ("spacer", "Space", true),
    ("divider", "Divider", true),
    ("launcher", "Start", true),
    ("tray", "Tray icons", true),
    ("search", "Search", true),
    ("overview", "Overview", true),
    ("controls", "System controls", true),
    ("stats", "Live stats", true),
    ("media", "Now playing", true),
    ("weather", "Weather", true),
    ("folder", "Folder stack", true),
    ("bin", "Recycle Bin", true),
    ("desktops", "Virtual desktops", true),
    ("peek", "Show desktop", true),
    ("text", "Text", true),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Piece {
    pub kind: String,
    #[serde(deserialize_with = "or_default")]
    pub skin: Skin,
    /// What this kind of piece can be told. Each reads its own and checks it when it does.
    #[serde(deserialize_with = "or_default")]
    pub options: Map<String, Value>,
}

impl Default for Piece {
    fn default() -> Self {
        Piece { kind: String::new(), skin: Skin::none(), options: Map::new() }
    }
}

impl Piece {
    pub fn of(kind: &str) -> Piece {
        Piece { kind: kind.into(), ..Piece::default() }
    }

    pub(super) fn with(mut self, key: &str, v: impl Into<Value>) -> Piece {
        self.options.insert(key.into(), v.into());
        self
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.options.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    pub fn number(&self, key: &str, default: u32, low: u32, high: u32) -> u32 {
        self.options.get(key).and_then(Value::as_f64).filter(|n| n.is_finite()).map_or(default, |n| n.clamp(low as f64, high as f64) as u32)
    }

    pub fn word<'a>(&'a self, key: &str, words: &[&'a str]) -> &'a str {
        self.options.get(key).and_then(Value::as_str).filter(|v| words.contains(v)).unwrap_or(words[0])
    }
}

/// An app that stays on the dock.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Pin {
    /// Its AppUserModelID, or the full path of its program in lower case.
    pub id: String,
    pub name: String,
    /// What to start when there is no AppUserModelID.
    pub path: String,
    pub args: String,
    /// A picture of the user's own, as a full path.
    pub icon: String,
}

/// A colour as the shared picker writes it, or one of `WORDS`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum Paint {
    Own(Fill),
    Word(String),
}

/// Colours that are looked up when they are drawn, so they change by themselves.
pub const WORDS: [(&str, &str); 2] = [("accent", "Windows accent colour"), ("wallpaper", "From the wallpaper")];

impl Paint {
    fn own(text: &str) -> Paint {
        Paint::Own(Fill::Plain(Colour::read(text).unwrap_or(Colour([0; 4]))))
    }

    /// False at 0% opacity.
    pub fn shows(&self) -> bool {
        match self {
            Paint::Own(f) => f.shows(),
            Paint::Word(_) => true,
        }
    }

    /// What it is now. `look_up` knows the words.
    pub fn now(&self, look_up: &dyn Fn(&str) -> Option<[u8; 3]>) -> Fill {
        match self {
            Paint::Own(f) => f.clone(),
            Paint::Word(w) => Fill::Plain(look_up(w).map_or(Colour([0x3a, 0x3c, 0x44, 255]), Colour::rgb)),
        }
    }
}

impl Default for Paint {
    fn default() -> Self {
        Paint::own("#00000000")
    }
}

/// How the back of a strip, a group or a piece looks.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Skin {
    /// The background. When it is clear there is no border, shadow or glow either.
    #[serde(deserialize_with = "or_default")]
    pub back: Paint,
    /// What is behind shows through blurred, where the background lets it.
    pub glass: bool,
    pub radius: u32,
    /// Corners that ease into the sides, as on Apple devices. Only with a radius, and not on
    /// the cassette.
    pub squircle: bool,
    pub border: u32,
    #[serde(deserialize_with = "or_default")]
    pub border_colour: Paint,
    pub shadow: u32,
    #[serde(deserialize_with = "or_default")]
    pub shadow_colour: Paint,
    pub glow: u32,
    #[serde(deserialize_with = "or_default")]
    pub glow_colour: Paint,
    /// Grain over the background, in percent.
    pub noise: u32,
    /// A picture over the background, as a full path. It fills the shape and is cut to it.
    pub picture: String,
    /// The housing of Ace Rig's own keys, in the place of the border and the round corners.
    pub cassette: bool,
}

impl Default for Skin {
    fn default() -> Self {
        Skin::none()
    }
}
/// A full path on a drive. A network path in a layout from somebody else would make Windows sign
/// in to their computer just to look at the picture.
pub fn local_path(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() > 3 && b.len() <= LONGEST && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') && !text.chars().any(char::is_control)
}

fn name(text: &mut String) {
    *text = text.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_string();
}

impl Skin {
    pub fn none() -> Skin {
        Skin {
            back: Paint::default(),
            glass: false,
            radius: 0,
            squircle: false,
            border: 0,
            border_colour: Paint::own("#ffffff33"),
            shadow: 0,
            shadow_colour: Paint::own("#00000066"),
            glow: 0,
            glow_colour: Paint::Word("accent".into()),
            noise: 0,
            picture: String::new(),
            cassette: false,
        }
    }

    fn glass(radius: u32) -> Skin {
        Skin { glass: true, radius, border: 1, shadow: 24, ..Skin::plain("#1a1b1e8c") }
    }

    fn plain(back: &str) -> Skin {
        Skin { back: Paint::own(back), ..Skin::none() }
    }

    /// Whether anything of it is drawn. This is the one place that rule is kept.
    pub fn seen(&self) -> bool {
        self.back.shows()
    }

    /// Whether one of its colours is looked up by this word.
    pub fn uses(&self, word: &str) -> bool {
        let is = |p: &Paint| matches!(p, Paint::Word(w) if w == word);
        self.seen() && (is(&self.back) || self.border > 0 && is(&self.border_colour) || self.shadow > 0 && is(&self.shadow_colour) || self.glow > 0 && is(&self.glow_colour))
    }

    /// How wide the border is drawn. A clear one is none.
    #[cfg(test)]
    pub fn border(&self) -> u32 {
        if self.seen() && self.border_colour.shows() {
            self.border
        } else {
            0
        }
    }

    /// How far it reaches out around its shape.
    pub fn halo(&self) -> u32 {
        if !self.seen() {
            return 0;
        }
        let out = |size: u32, p: &Paint| if p.shows() { size } else { 0 };
        // The shadow lies a quarter lower than the shape.
        (out(self.shadow, &self.shadow_colour) * 5).div_ceil(4).max(out(self.glow, &self.glow_colour))
    }

    fn clean(&mut self) {
        self.radius = self.radius.min(200);
        self.border = self.border.min(12);
        self.shadow = self.shadow.min(60);
        self.glow = self.glow.min(60);
        self.noise = self.noise.min(100);
        let plain = Skin::none();
        for (p, or) in [(&mut self.back, plain.back), (&mut self.border_colour, plain.border_colour), (&mut self.shadow_colour, plain.shadow_colour), (&mut self.glow_colour, plain.glow_colour)] {
            if matches!(p, Paint::Word(w) if !WORDS.iter().any(|x| x.0 == w.as_str())) {
                *p = or;
            }
        }
        if !local_path(&self.picture) {
            self.picture.clear();
        }
    }
}

/// What the page may take as a picture. `clean` drops others too, but then nobody is told.
pub fn picture_path(text: &str) -> Result<(), String> {
    if text.is_empty() || local_path(text) {
        Ok(())
    } else {
        Err("The picture has to be on a drive of this PC.".into())
    }
}

/// Ids name windows and saved state, so each is plain and used once.
fn own_id(id: &mut String, taken: &mut Vec<String>, kind: &str) {
    let plain = !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !plain || taken.contains(id) {
        *id = (1..).map(|n| format!("{kind}-{n}")).find(|n| !taken.contains(n)).unwrap_or_default();
    }
    taken.push(id.clone());
}

/// What may be in a layout that is shared, on its way out and in. Paths and towns say who the user
/// is and where he lives, and one from somebody else could open anything on this PC.
fn only_looks(strips: &mut [Strip]) {
    for s in strips {
        let skins = std::iter::once(&mut s.skin).chain(s.groups.iter_mut().flat_map(|g| std::iter::once(&mut g.skin).chain(g.pieces.iter_mut().map(|p| &mut p.skin))));
        skins.for_each(|k| k.picture.clear());
        for p in s.groups.iter_mut().flat_map(|g| &mut g.pieces) {
            p.options.retain(|_, v| !v.as_str().is_some_and(|t| t.contains(['\\', '/', ':'])) && !v.is_object() && !v.is_array());
            let own: &[&str] = match p.kind.as_str() {
                "weather" => &["town", "country", "region", "lat", "lon"],
                "folder" => &["path"],
                _ => &[],
            };
            p.options.retain(|k, _| !own.contains(&k.as_str()));
        }
    }
}

/// What is left free between an icon and each side of its strip: a dot of 4 with 1 around it.
pub const BESIDE_ICON: u32 = 6;

fn clean_strips(strips: &mut Vec<Strip>) {
    strips.truncate(MOST_STRIPS);
    let (mut strip_ids, mut group_ids) = (Vec::new(), Vec::new());
    for s in strips {
        own_id(&mut s.id, &mut strip_ids, "strip");
        name(&mut s.name);
        s.thickness = s.thickness.clamp(20, 200);
        s.margin = s.margin.min(80);
        s.ends = s.ends.min(400);
        s.split = s.split.min(400);
        s.grow = s.grow.clamp(100, 250);
        s.reach = s.reach.clamp(10, 60);
        s.grow_in_ms = s.grow_in_ms.min(1000);
        s.grow_out_ms = s.grow_out_ms.min(1000);
        // Room on both sides for the dots of open windows, clear of the border and of the icon.
        s.icon = s.icon.clamp(12, s.thickness.saturating_sub(BESIDE_ICON * 2).max(12));
        s.skin.clean();
        s.groups.truncate(MOST_GROUPS);
        for g in &mut s.groups {
            own_id(&mut g.id, &mut group_ids, "group");
            name(&mut g.name);
            g.gap = g.gap.min(100);
            g.pad = g.pad.min(100);
            g.skin.clean();
            g.pieces.truncate(MOST_PIECES);
            g.pieces.retain(|p| !p.kind.is_empty() && p.kind.len() <= 24 && p.kind.bytes().all(|b| b.is_ascii_lowercase()));
            g.pieces.iter_mut().for_each(|p| p.skin.clean());
        }
    }
}

impl Strip {
    /// Its own look, those of its groups and those of their pieces.
    pub fn skins(&self) -> impl Iterator<Item = &Skin> {
        std::iter::once(&self.skin).chain(self.groups.iter().flat_map(|g| std::iter::once(&g.skin).chain(g.pieces.iter().map(|p| &p.skin))))
    }
}

impl Dock {
    /// The towns whose weather is to be shown, if the user agreed to that.
    pub fn towns(&self) -> Vec<(i32, i32)> {
        let mut all: Vec<_> = self.strips.iter().filter(|_| self.weather).flat_map(|s| &s.groups).flat_map(|g| &g.pieces).filter_map(super::towns::Town::of).map(|t| (t.lat, t.lon)).collect();
        all.extend(self.dash_towns.iter().filter(|_| self.weather).map(|t| (t.lat, t.lon)));
        all.sort();
        all.dedup();
        all
    }

    /// Every look that is drawn.
    pub fn skins(&self) -> impl Iterator<Item = &Skin> {
        self.strips.iter().flat_map(Strip::skins).filter(|s| s.seen())
    }

    /// After an update a dock looks as it did before: what is new comes when the user picks a
    /// layout again or adds it. True when something had to be left out.
    fn stay_as_seen(&mut self) -> bool {
        let mut left_out = false;
        for g in self.strips.iter_mut().flat_map(|s| &mut s.groups) {
            let before = g.pieces.len();
            g.pieces.retain(|p| FIRST.contains(&p.kind.as_str()));
            left_out |= g.pieces.len() != before;
            for p in g.pieces.iter_mut().filter(|p| p.kind == "apps") {
                for new in ["bounce", "badges", "progress"] {
                    p.options.entry(new).or_insert(false.into());
                    left_out = true;
                }
            }
        }
        left_out
    }

    pub fn clean(mut self) -> Dock {
        if self.version < SAVED {
            if self.stay_as_seen() {
                self.layout = "own".into();
            }
            // It had no such shortcut, and another program may be used to having it.
            self.reveal.clear();
        }
        self.version = SAVED;
        // The dashboard's towns: each a town, once, and only so many.
        let mut seen: Vec<(i32, i32)> = Vec::new();
        self.dash_towns.retain(|t| t.fits() && !seen.contains(&(t.lat, t.lon)) && { seen.push((t.lat, t.lon)); true });
        self.dash_towns.truncate(DASH_TOWNS);
        if self.layout != "own" && preset(&self.layout).is_none() {
            self.layout = "own".into();
        }
        if !REVEALS.iter().any(|e| e.0 == self.reveal) {
            self.reveal = REVEALS[1].0.into();
        }
        if !ESCAPES.iter().any(|e| e.0 == self.escape) {
            self.escape = ESCAPES[0].0.into();
        }
        clean_strips(&mut self.strips);
        self.pins.truncate(MOST_PINS);
        let mut seen: Vec<String> = Vec::new();
        self.pins.retain_mut(|p| {
            name(&mut p.name);
            if !local_path(&p.icon) {
                p.icon.clear();
            }
            let fresh = !p.id.is_empty() && p.id.len() <= LONGEST && !seen.contains(&p.id.to_lowercase());
            seen.push(p.id.to_lowercase());
            fresh
        });
        self
    }

    /// A layout as a file to share: only how it looks, never the apps on it.
    pub fn export(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&serde_json::json!({ "format": FORMAT, "version": VERSION, "strips": self.shared() })).map_err(|e| e.to_string())
    }

    /// The strips as they may leave this PC: without pictures, paths and towns.
    pub fn shared(&self) -> Vec<Strip> {
        let mut strips = self.strips.clone();
        only_looks(&mut strips);
        strips
    }

    /// Takes strips that came from elsewhere, as a list. Whether the dock is on and what is pinned
    /// stay.
    pub fn take(&mut self, strips: &Value) -> Result<(), String> {
        let mut strips: Vec<Strip> = each(strips.clone()).map_err(|_| "These are not the strips of a dock.")?;
        if strips.is_empty() {
            return Err("There is nothing in this layout.".into());
        }
        clean_strips(&mut strips);
        // Whoever wrote the file may not have left them out. Paths and towns are only ever chosen
        // here.
        only_looks(&mut strips);
        self.strips = strips;
        self.layout = "own".into();
        Ok(())
    }

    /// Takes the strips of a shared layout. Whether the dock is on and what is pinned stay.
    pub fn import(&mut self, text: &str) -> Result<(), String> {
        const NOT_ONE: &str = "This is not a dock layout from Ace Rig.";
        if text.len() > LARGEST_FILE {
            return Err(NOT_ONE.into());
        }
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| NOT_ONE)?;
        if v["format"] != FORMAT {
            return Err(NOT_ONE.into());
        }
        if v["version"].as_u64().unwrap_or(0) > VERSION as u64 {
            return Err("This layout was made by a later version of Ace Rig.".into());
        }
        self.take(&v["strips"])
    }
}

// ---------- ready-made layouts ----------

pub const PRESETS: [(&str, &str, &str); 4] = [
    ("split", "Side split", "Apps in the middle of the right edge, tray and clock at its bottom. Each comes out where you touch."),
    ("macos", "macOS", "A dock in the middle of the bottom edge, and a slim bar along the top."),
    ("kde", "Linux panel", "One panel along the bottom, with everything on it, like KDE."),
    ("gnome", "Linux top bar", "A dark bar along the top with the clock in the middle, and a dock that hides, like GNOME."),
];

fn group(id: &str, name: &str, place: Place, pieces: Vec<Piece>) -> Group {
    Group { id: id.into(), name: name.into(), place, pieces, ..Group::default() }
}

fn all(kinds: &[&str]) -> Vec<Piece> {
    kinds.iter().map(|k| Piece::of(k)).collect()
}

pub fn preset(id: &str) -> Option<Vec<Strip>> {
    let bar = |id: &str, name: &str, edge: Edge, thickness: u32, groups: Vec<Group>| Strip { id: id.into(), name: name.into(), edge, thickness, margin: 0, ends: 0, fill: true, show: Show::Always, reserve: true, icon: thickness * 6 / 10, groups, ..Strip::default() };
    Some(match id {
        "macos" => vec![
            Strip {
                id: "dock".into(),
                name: "Dock".into(),
                thickness: 68,
                icon: 48,
                grow: 160,
                groups: vec![Group { skin: Skin::glass(20), ..group("dock-apps", "Apps", Place::Center, all(&["launcher", "apps", "divider", "folder", "bin"])) }],
                ..Strip::default()
            },
            Strip {
                skin: Skin { shadow: 0, border: 0, ..Skin::glass(0) },
                ..bar("top", "Top bar", Edge::Top, 28, vec![group("top-left", "Left", Place::Start, all(&["search", "media"])), group("top-right", "Right", Place::End, all(&["stats", "tray", "controls", "clock"]))])
            },
        ],
        "split" => vec![Strip {
            id: "side".into(),
            name: "Side".into(),
            edge: Edge::Right,
            thickness: 68,
            icon: 44,
            grow: 150,
            groups: vec![
                Group { skin: Skin::glass(20), ..group("side-apps", "Apps", Place::Center, all(&["launcher", "apps"])) },
                Group { skin: Skin::glass(20), ..group("side-tray", "Tray and clock", Place::End, all(&["tray", "controls", "clock"])) },
            ],
            ..Strip::default()
        }],
        "kde" => vec![Strip {
            skin: Skin::plain("#1a1b1eeb"),
            ..bar("panel", "Panel", Edge::Bottom, 44, vec![group("panel-apps", "Apps", Place::Start, vec![Piece::of("launcher"), Piece::of("desktops"), Piece::of("apps").with("labels", "beside")]), group("panel-end", "Tray and clock", Place::End, all(&["tray", "controls", "clock", "peek"]))])
        }],
        "gnome" => vec![
            Strip {
                skin: Skin::plain("#000000"),
                ..bar("top", "Top bar", Edge::Top, 32, vec![group("top-left", "Left", Place::Start, all(&["overview", "desktops"])), group("top-middle", "Clock", Place::Center, vec![Piece::of("clock").with("date", true)]), group("top-right", "Right", Place::End, all(&["tray", "controls"]))])
            },
            Strip {
                id: "dash".into(),
                name: "Dash".into(),
                thickness: 72,
                icon: 48,
                groups: vec![Group { skin: Skin { radius: 24, ..Skin::plain("#1a1b1ed9") }, ..group("dash-apps", "Apps", Place::Center, all(&["apps", "divider", "launcher"])) }],
                ..Strip::default()
            },
        ],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_leaves_room_for_the_dots_beside_it() {
        let strip = |thickness, icon| {
            let mut all = vec![Strip { thickness, icon, ..Strip::default() }];
            clean_strips(&mut all);
            all[0].icon
        };
        assert_eq!(strip(44, 37), 32, "the dots lay on the border and on the icon");
        assert_eq!(strip(64, 44), 44);
        assert_eq!(strip(20, 20), 12);
    }
    use serde_json::json;

    fn dock(v: Value) -> Dock {
        #[derive(Deserialize)]
        struct S {
            #[serde(deserialize_with = "lenient")]
            dock: Dock,
        }
        serde_json::from_value::<S>(json!({ "dock": v })).unwrap().dock
    }

    #[test]
    fn it_is_off_until_it_is_turned_on() {
        assert!(!Dock::default().on);
        for v in [json!(null), json!(7), json!({ "strips": "none" }), json!({ "on": "yes" })] {
            assert!(!dock(v).on);
        }
    }

    #[test]
    fn ready_made_layouts_are_already_clean() {
        for (id, ..) in PRESETS {
            let d = Dock { layout: id.into(), strips: preset(id).unwrap(), ..Dock::default() };
            assert_eq!(d.clone().clean(), d, "{id}");
            assert!(d.strips.iter().flat_map(|s| &s.groups).flat_map(|g| &g.pieces).all(|p| KINDS.iter().any(|k| k.0 == p.kind)), "{id}");
            assert_eq!(dock(serde_json::to_value(&d).unwrap()), d);
        }
        assert!(preset("other").is_none());
    }

    #[test]
    fn one_bad_entry_does_not_lose_the_rest() {
        let d = dock(json!({ "on": true, "strips": [
            { "id": "a", "edge": "left", "thickness": 9999, "groups": [{ "id": "g", "pieces": [{ "kind": "clock" }, 5, { "kind": "../x" }] }, "bad"] },
            { "edge": "sideways" },
            { "id": "a", "show": "sometimes", "groups": [{ "id": "g" }] },
        ] }));
        assert!(d.on);
        assert_eq!(d.strips.len(), 2);
        assert_eq!((d.strips[0].thickness, d.strips[0].edge), (200, Edge::Left));
        assert_eq!(d.strips[0].groups.len(), 1);
        assert_eq!(d.strips[0].groups[0].pieces, vec![Piece::of("clock")]);
        // Ids stay apart, across strips too.
        assert_ne!(d.strips[0].id, d.strips[1].id);
        assert_ne!(d.strips[0].groups[0].id, d.strips[1].groups[0].id);
        assert_eq!(d.strips[1].show, Show::Hide);
    }

    #[test]
    fn no_background_means_no_border_shadow_or_glow() {
        let mut k = Skin { border: 3, shadow: 20, glow: 30, ..Skin::glass(10) };
        assert_eq!((k.seen(), k.border(), k.halo()), (true, 3, 30));
        // Quite clear, with every other choice still made.
        k.back = Paint::own("#1a1b1e00");
        assert_eq!((k.seen(), k.border(), k.halo()), (false, 0, 0));
        // A clear border is no border, and the rest stays.
        k = Skin { back: Paint::Word("accent".into()), border_colour: Paint::own("#ffffff00"), ..k };
        assert_eq!((k.border(), k.halo()), (0, 30));
    }

    #[test]
    fn corners_are_round_until_a_squircle_is_asked_for() {
        // A skin saved before there were squircles.
        let old: Skin = serde_json::from_value(json!({ "back": "#1a1b1ecc", "radius": 20, "border": 1 })).unwrap();
        assert!(!old.squircle && !Skin::none().squircle && !Dock::default().strips.iter().any(|s| s.skin.squircle || s.groups.iter().any(|g| g.skin.squircle)));
        assert_eq!(old, Skin { radius: 20, border: 1, ..Skin::plain("#1a1b1ecc") });
        let new: Skin = serde_json::from_value(json!({ "back": "#1a1b1ecc", "radius": 20, "squircle": true })).unwrap();
        assert!(new.squircle);
        assert_eq!(serde_json::to_value(&new).unwrap()["squircle"], json!(true));
    }

    #[test]
    fn colours_and_paths_from_others_are_checked() {
        let two = json!({ "angle": 90, "stops": [{ "at": 0, "colour": "#102030" }, { "at": 100, "colour": "#10203000" }] });
        let mut k: Skin = serde_json::from_value(json!({ "back": two, "border_colour": "url(x)", "shadow_colour": 5, "glow_colour": "wallpaper", "picture": r"\\host\share\a.png" })).unwrap();
        k.clean();
        assert_eq!(serde_json::to_value(&k.back).unwrap(), two);
        assert_eq!((k.border_colour, k.picture.as_str()), (Skin::none().border_colour, ""));
        assert!(!k.shadow_colour.shows());
        assert_eq!(k.glow_colour.now(&|w| (w == "wallpaper").then_some([1, 2, 3])), Fill::Plain(Colour([1, 2, 3, 255])));
        assert!(local_path(r"C:\a\b.png") && !local_path("//host/x") && !local_path("https://a/b") && !local_path(r"..\a.png"));
    }
    #[test]
    fn a_strip_saved_before_growth_had_times_gets_them() {
        let old: Strip = serde_json::from_value(json!({ "id": "a", "grow": 160, "reach": 25 })).unwrap();
        assert_eq!((old.grow_in_ms, old.grow_out_ms), (90, 260));
        let mut all = vec![Strip { grow_in_ms: 0, grow_out_ms: 99_999, ..old }];
        clean_strips(&mut all);
        assert_eq!((all[0].grow_in_ms, all[0].grow_out_ms), (0, 1000), "at once is a choice, and nothing takes for ever");
    }

    #[test]
    fn a_dock_from_before_an_update_looks_as_it_did() {
        let kinds = |d: &Dock| d.strips.iter().flat_map(|s| &s.groups).flat_map(|g| &g.pieces).map(|p| p.kind.clone()).collect::<Vec<_>>();
        let old = dock(json!({ "version": 1, "layout": "split", "strips": preset("split").unwrap() }));
        assert_eq!(kinds(&old), ["launcher", "apps", "tray", "clock"]);
        assert!(!old.strips[0].groups[0].pieces[1].flag("bounce", true));
        // So that the layout it came from can be picked again.
        assert_eq!((old.layout.as_str(), old.version, old.reveal.as_str()), ("own", SAVED, ""));
        // It is done once: what the user adds afterwards stays.
        let mut now = old;
        now.strips[0].groups[0].pieces.push(Piece::of("bin"));
        let again = dock(serde_json::to_value(&now).unwrap());
        assert!(kinds(&again).contains(&"bin".to_string()));
        assert_eq!(kinds(&Dock::default().clean()), ["launcher", "apps", "tray", "controls", "clock"]);
    }

    #[test]
    fn a_shared_layout_carries_no_apps_or_paths() {
        let mut d = Dock { on: true, pins: vec![Pin { id: "app".into(), path: r"C:\secret\app.exe".into(), ..Pin::default() }], ..Dock::default() };
        d.strips[0].skin.picture = r"C:\Users\someone\a.png".into();
        d.strips[0].groups[0].pieces.push(Piece::of("folder").with("path", r"C:\Users\someone").with("fan", true));
        let text = d.export().unwrap();
        assert!(!text.contains("secret") && !text.contains("someone") && text.contains("\"fan\""));
        let mut other = Dock { pins: vec![Pin { id: "mine".into(), ..Pin::default() }], ..Dock::default() };
        let hostile = text.replacen("\"strips\"", "\"on\": true, \"pins\": [{\"id\": \"evil\", \"path\": \"C:\\\\evil.exe\"}], \"strips\"", 1);
        other.import(&hostile).unwrap();
        assert!(!other.on);
        assert_eq!(other.pins[0].id, "mine");
        assert_eq!(other.layout, "own");
        // One that was written by hand, with what an export leaves out.
        let mut own = Dock::default();
        own.strips[0].skin.picture = r"C:\a.png".into();
        own.strips[0].groups[0].skin.picture = r"C:\b.png".into();
        let mut folder = Piece::of("folder").with("path", r"C:\Windows\System32\calc.exe").with("sort", "name");
        folder.skin.picture = r"C:\c.png".into();
        own.strips[0].groups[0].pieces = vec![folder];
        let file = serde_json::json!({ "format": FORMAT, "version": VERSION, "strips": own.strips }).to_string();
        assert!(file.contains("calc.exe") && file.contains("a.png"));
        other.import(&file).unwrap();
        let got = serde_json::to_string(&other.strips).unwrap();
        assert!(!got.contains(":\\\\") && !got.contains("calc") && !got.contains(".png") && got.contains("\"sort\""), "{got}");
        for bad in ["", "{}", "[]", r#"{"format":"ace-rig-dock","version":99,"strips":[{}]}"#, r#"{"format":"ace-rig-dock","version":1,"strips":[]}"#] {
            assert!(other.import(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_town_is_only_ever_chosen_here() {
        let town = |lat: i32| Piece::of("weather").with("town", "Oslo").with("country", "NO").with("lat", lat).with("lon", 1075).with("unit", "f");
        let mut d = Dock { weather: true, ..Dock::default() };
        d.strips[0].groups[0].pieces.extend([town(5991), town(5991), town(99_999), Piece::of("weather")]);
        assert_eq!(d.towns(), [(5991, 1075)]);
        assert!(Dock { weather: false, ..d.clone() }.towns().is_empty(), "nothing is asked before the user agreed");
        // A town of the dashboard's own is asked for as well, once, and only after agreeing.
        let sheffield = super::super::towns::Town { name: "Sheffield".into(), country: "GB".into(), region: "England".into(), lat: 5338, lon: -147 };
        let bad = super::super::towns::Town { name: String::new(), ..sheffield.clone() };
        let with = Dock { dash_towns: vec![sheffield.clone(), sheffield.clone(), bad], ..d.clone() }.clean();
        assert_eq!(with.dash_towns, [sheffield]);
        assert_eq!(with.towns(), [(5338, -147), (5991, 1075)]);
        assert_eq!(Dock { weather: false, ..with.clone() }.towns(), []);
        let text = d.export().unwrap();
        assert!(!text.contains("Oslo") && !text.contains("5991") && text.contains("\"unit\""));
        let mut other = Dock { weather: true, ..Dock::default() };
        other.import(&text.replace("\"unit\"", "\"town\": \"Oslo\", \"country\": \"NO\", \"lat\": 5991, \"lon\": 1075, \"unit\"")).unwrap();
        assert!(other.towns().is_empty());
    }

    #[test]
    fn looks_words_up_only_where_they_are_seen() {
        let word = || Paint::Word("wallpaper".into());
        assert!(Skin { back: word(), ..Skin::none() }.uses("wallpaper"));
        let border = |border| Skin { border, border_colour: word(), ..Skin::plain("#ffffff") };
        assert!(border(1).uses("wallpaper") && !border(0).uses("wallpaper") && !border(1).uses("accent"));
        assert!(!Skin { border: 1, border_colour: word(), ..Skin::none() }.uses("wallpaper"), "a clear background draws nothing");
        let mut d = Dock::default();
        d.strips[0].groups[0].pieces[0].skin = Skin { back: word(), ..Skin::none() };
        assert_eq!(d.skins().filter(|s| s.uses("wallpaper")).count(), 1);
    }

    #[test]
    fn there_is_always_a_shortcut_to_turn_it_off() {
        // None is a choice, and nothing at all is not.
        let reveal = |v: Value| lenient(v).unwrap().reveal;
        assert_eq!([reveal(serde_json::json!({ "reveal": "" })), reveal(serde_json::json!({})), reveal(serde_json::json!({ "reveal": "Ctrl+C" }))], ["", "Ctrl+Alt+Home", "Ctrl+Alt+Home"]);
        let read = |v: Value| lenient(v).unwrap().escape;
        assert_eq!(read(serde_json::json!({ "escape": "Ctrl+Alt+Shift+K" })), "Ctrl+Alt+Shift+K");
        assert_eq!((read(serde_json::json!({ "escape": "D" })), read(serde_json::json!({}))), (ESCAPES[0].0.into(), ESCAPES[0].0.into()));
        assert_eq!((escape_key("Ctrl+Alt+Shift+K"), escape_key("")), (0x4b, 0x44));
    }

    #[test]
    fn an_app_is_pinned_once() {
        let pin = |id: &str| Pin { id: id.into(), ..Pin::default() };
        let d = Dock { pins: vec![pin("A.b"), pin("a.B"), pin(""), pin("c")], ..Dock::default() }.clean();
        assert_eq!(d.pins.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["A.b", "c"]);
    }

    #[test]
    fn a_piece_reads_its_options_safely() {
        let p = Piece::of("apps").with("size", 900).with("labels", "yes").with("click", "format");
        assert_eq!((p.number("size", 40, 10, 100), p.flag("labels", false), p.word("click", &["switch", "cycle"])), (100, false, "switch"));
    }
}
