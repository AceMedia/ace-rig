//! The Style pages: how windows look, as one choice per part, so people can mix.
//!
//! A look is data and nothing else: switches, numbers, colours and words from fixed lists. It
//! is the same whether it comes from the pages, the saved settings or a file someone sent, and
//! every value goes through `Look::set`. What cannot be understood falls back to "as Windows
//! has it" on its own, without taking the rest along.
//!
//! The thread of the window tools does the work, because the outline is the border it draws.

use crate::buttons_art::{self as art, Buttons, Inactive};
use crate::controls::{Choice, Control, Kind};
use crate::windows_tools as tools;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// ---------- what a look is made of ----------

const FORMAT: &str = "ace-rig-look";
const VERSION: u64 = 1;
/// The word for "as Windows has it", for a value and for a whole part.
const WINDOWS: &str = "windows";
/// A look is well under 2 KB. Anything much larger is not one.
const LARGEST: usize = 64 * 1024;
const MOST_MIXES: usize = 50;
const MOST_PROGRAMS: usize = 100;
const LONGEST_NAME: usize = 40;

type Words = &'static [(&'static str, &'static str)];

enum Shape {
    Switch,
    /// Lowest, highest, step, unit.
    Number(u32, u32, u32, &'static str),
    /// One of these.
    Pick(Words),
    /// One of these, or a colour as #rrggbb.
    Colour(Words),
}

/// A value in the tables below.
#[derive(Clone, Copy)]
enum Plain {
    Off,
    On,
    Number(u32),
    Word(&'static str),
}

impl Plain {
    fn value(self) -> Value {
        match self {
            Plain::Off => json!(false),
            Plain::On => json!(true),
            Plain::Number(n) => json!(n),
            Plain::Word(w) => json!(w),
        }
    }
}

struct Field {
    /// The part it belongs to comes first, then where it is in the file.
    id: &'static str,
    label: &'static str,
    help: &'static str,
    shape: Shape,
    /// What it holds when it is left as Windows has it.
    plain: Plain,
}

/// id, name, whether this version of Ace Rig can do it. The others are kept in a look, so
/// that one made by a later version is not cut down by being saved here.
const PARTS: [(&str, &str, bool); 6] = [
    ("corners", "Corners", true),
    ("outline", "Outlines", true),
    ("title_bar", "Title bar", true),
    ("glass", "Glass", true),
    ("buttons", "Window buttons", true),
    ("dock", "Dock and taskbar", false),
];

/// Start of an id, and the heading its fields are under on the Windows page.
const GROUPS: [(&str, &str); 6] = [
    ("buttons.", "Window buttons"),
    ("outline.active.", "Outline of the active window"),
    ("outline.others.", "Outline of the other windows"),
    ("corners.", "Corners"),
    ("title_bar.", "Title bar"),
    ("glass.", "Glass"),
];

const LEAVE: (&str, &str) = (WINDOWS, "As Windows has it");
const ACCENT: (&str, &str) = ("accent", "Windows accent colour");
/// For a colour that is the button style's own.
const OWN: (&str, &str) = ("style", "The style's own");

const fn field(id: &'static str, label: &'static str, help: &'static str, shape: Shape, plain: Plain) -> Field {
    Field { id, label, help, shape, plain }
}

const FIELDS: [Field; 27] = [
    field("outline.active.on", "Draw an outline", "Around the window you are using. Not on maximised windows or over full-screen games.", Shape::Switch, Plain::Off),
    field("outline.active.colour", "Colour", "", Shape::Colour(&[ACCENT]), Plain::Word("accent")),
    field("outline.active.fade_to", "Fade to", "A second colour, from the top left to the bottom right.", Shape::Colour(&[("none", "One colour only"), ACCENT]), Plain::Word("none")),
    field("outline.active.thickness", "Thickness", "", Shape::Number(1, 12, 1, "px"), Plain::Number(3)),
    field("outline.active.glow", "Glow", "How far a soft edge reaches out from the outline.", Shape::Number(0, 30, 1, "px"), Plain::Number(0)),
    field("outline.active.follow", "Match the window's corners", "Off: the outline has square corners.", Shape::Switch, Plain::On),
    field("outline.active.line", "Windows' own thin line", "The line one pixel wide that Windows draws around the active window.", Shape::Colour(&[LEAVE, ("none", "Hidden"), ACCENT]), Plain::Word(WINDOWS)),
    field("outline.others.on", "Draw an outline", "Around every other open window.", Shape::Switch, Plain::Off),
    field("outline.others.colour", "Colour", "", Shape::Colour(&[ACCENT]), Plain::Word("#808088")),
    field("outline.others.fade_to", "Fade to", "A second colour, from the top left to the bottom right.", Shape::Colour(&[("none", "One colour only"), ACCENT]), Plain::Word("none")),
    field("outline.others.thickness", "Thickness", "", Shape::Number(1, 12, 1, "px"), Plain::Number(1)),
    field("outline.others.glow", "Glow", "How far a soft edge reaches out from the outline.", Shape::Number(0, 30, 1, "px"), Plain::Number(0)),
    field("outline.others.follow", "Match the window's corners", "Off: the outline has square corners.", Shape::Switch, Plain::On),
    field("outline.others.line", "Windows' own thin line", "The line one pixel wide that Windows draws around windows you are not using.", Shape::Colour(&[LEAVE, ("none", "Hidden"), ACCENT]), Plain::Word(WINDOWS)),
    field("corners.style", "Window corners", "Windows offers these three. Other shapes, such as squircles, cannot be set this way.", Shape::Pick(&[LEAVE, ("round", "Round"), ("small", "Slightly round"), ("square", "Square")]), Plain::Word(WINDOWS)),
    field("title_bar.mode", "Light or dark", "", Shape::Pick(&[LEAVE, ("light", "Light"), ("dark", "Dark")]), Plain::Word(WINDOWS)),
    field("title_bar.colour", "Colour", "A colour here covers the glass on the title bar.", Shape::Colour(&[LEAVE, ACCENT]), Plain::Word(WINDOWS)),
    field("title_bar.text", "Text colour", "", Shape::Colour(&[LEAVE, ACCENT]), Plain::Word(WINDOWS)),
    field("glass.backdrop", "Behind the window", "Mica takes its tint from your wallpaper. Acrylic blurs what is behind the window.", Shape::Pick(&[LEAVE, ("none", "None"), ("mica", "Mica"), ("acrylic", "Acrylic"), ("tabbed", "Mica, stronger tint")]), Plain::Word(WINDOWS)),
    field("buttons.style", "Minimise, maximise and close", "Drawn over Windows' own buttons, which still do the work. They stay at the top right in every style.", Shape::Pick(&[LEAVE, ("cassette", "Cassette"), ("traffic", "Traffic lights"), ("linux", "Linux, round"), ("linux_plain", "Linux, symbols only")]), Plain::Word(WINDOWS)),
    field("buttons.size", "Size", "How much of the title bar's height they may use.", Shape::Number(60, 100, 5, "%"), Plain::Number(90)),
    field("buttons.symbols", "Symbols", "", Shape::Pick(&[("always", "Always"), ("hover", "When the pointer is on them")]), Plain::Word("always")),
    field("buttons.minimise", "Minimise", "", Shape::Colour(&[OWN, ACCENT]), Plain::Word(OWN.0)),
    field("buttons.maximise", "Maximise", "", Shape::Colour(&[OWN, ACCENT]), Plain::Word(OWN.0)),
    field("buttons.close", "Close", "", Shape::Colour(&[OWN, ACCENT]), Plain::Word(OWN.0)),
    field("buttons.inactive", "On windows you are not using", "They look awake again when the pointer is on them.", Shape::Pick(&[("same", "The same"), ("faded", "Faded"), ("grey", "Grey")]), Plain::Word("faded")),
    field("dock.style", "Dock and taskbar", "", Shape::Pick(&[LEAVE, ("dock", "Dock"), ("slim", "Slim")]), Plain::Word(WINDOWS)),
];

/// "#rrggbb" and nothing else is a colour.
fn hex(text: &str) -> Option<[u8; 3]> {
    let digits = text.strip_prefix('#').filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let v = u32::from_str_radix(digits, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

impl Field {
    fn part(&self) -> &'static str {
        self.id.split('.').next().unwrap_or_default()
    }

    /// The value as it is kept, if it is one this field can hold.
    fn check(&self, v: &Value) -> Option<Value> {
        let one_of = |words: Words| v.as_str().and_then(|s| words.iter().find(|w| w.0 == s)).map(|w| json!(w.0));
        match &self.shape {
            Shape::Switch => v.as_bool().map(Value::from),
            Shape::Number(lo, hi, ..) => v.as_f64().filter(|n| n.is_finite()).map(|n| json!(n.round().clamp(*lo as f64, *hi as f64) as u32)),
            Shape::Pick(words) => one_of(words),
            Shape::Colour(words) => one_of(words).or_else(|| v.as_str().filter(|s| hex(s).is_some()).map(|s| json!(s.to_lowercase()))),
        }
    }
}

/// A name as it may be shown and used in a file's name: no signs that mean something in a path,
/// an address or a command.
fn clean_name(name: &str) -> String {
    let kept: String = name.chars().map(|c| if c.is_alphanumeric() || " -_'()+,".contains(c) { c } else { ' ' }).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST_NAME).collect::<String>().trim().to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    name: String,
    /// Every field, always.
    values: BTreeMap<&'static str, Value>,
}

impl Default for Look {
    fn default() -> Self {
        Look { name: String::new(), values: FIELDS.iter().map(|f| (f.id, f.plain.value())).collect() }
    }
}

impl Look {
    /// The only way in for a value.
    fn set(&mut self, id: &str, v: &Value) -> Result<(), String> {
        let f = FIELDS.iter().find(|f| f.id == id).ok_or_else(|| format!("unknown setting: {id}"))?;
        let v = f.check(v).ok_or_else(|| format!("\"{}\" cannot be set to that.", f.label))?;
        self.values.insert(f.id, v);
        Ok(())
    }

    fn word(&self, id: &str) -> &str {
        self.values.get(id).and_then(Value::as_str).unwrap_or(WINDOWS)
    }

    fn number(&self, id: &str) -> u32 {
        self.values.get(id).and_then(Value::as_u64).unwrap_or(0) as u32
    }

    fn is_on(&self, id: &str) -> bool {
        self.values.get(id).and_then(Value::as_bool).unwrap_or(false)
    }

    fn part(&self, part: &str) -> Vec<(&'static str, &Value)> {
        FIELDS.iter().filter(|f| f.part() == part).filter_map(|f| Some((f.id, self.values.get(f.id)?))).collect()
    }

    fn take_part(&mut self, from: &Look, part: &str) {
        for (id, v) in from.part(part) {
            self.values.insert(id, v.clone());
        }
    }

    /// The parts as they are written: one that is left alone is a single word.
    fn parts(&self) -> Value {
        let plain = Look::default();
        let mut parts = Map::new();
        for (part, ..) in PARTS {
            let mine = self.part(part);
            if mine == plain.part(part) {
                parts.insert(part.into(), json!(WINDOWS));
                continue;
            }
            for (id, v) in mine {
                let mut at = &mut parts;
                let (path, last) = id.rsplit_once('.').unwrap_or(("", id));
                for step in path.split('.') {
                    // Always an object: every id in the table goes as deep as its neighbours.
                    at = at.entry(step).or_insert_with(|| json!({})).as_object_mut().expect("ids do not nest in each other");
                }
                at.insert(last.into(), v.clone());
            }
        }
        Value::Object(parts)
    }

    fn write(&self) -> Value {
        json!({ "format": FORMAT, "version": VERSION, "name": self.name, "parts": self.parts() })
    }

    /// Reads what `write` made, or what someone made of it. Answers with a line for each thing
    /// that was left out.
    fn read(v: &Value) -> (Look, Vec<String>) {
        let (mut look, mut left_out) = (Look { name: clean_name(v["name"].as_str().unwrap_or_default()), ..Look::default() }, Vec::new());
        let nothing = Map::new();
        let parts = v["parts"].as_object().unwrap_or(&nothing);
        let strange = parts.keys().filter(|k| !PARTS.iter().any(|p| p.0 == *k)).count();
        if strange > 0 {
            left_out.push(format!("Parts this version does not know: {strange}."));
        }
        for (part, name, _) in PARTS {
            let Some(p) = parts.get(part).filter(|p| p.as_str() != Some(WINDOWS)) else { continue };
            if !p.is_object() {
                left_out.push(format!("{name}: could not be read, so it stays as Windows has it."));
                continue;
            }
            for f in FIELDS.iter().filter(|f| f.part() == part) {
                let mut found = Some(p);
                for step in f.id.split('.').skip(1) {
                    // A group that is not one, such as a number for a whole outline, is bad too.
                    found = found.and_then(|at| if at.is_object() { at.get(step) } else { Some(&Value::Null) });
                }
                if found.is_some_and(|v| look.set(f.id, v).is_err()) {
                    left_out.push(format!("{name}, {}: could not be read, so the usual value is used.", f.label.to_lowercase()));
                }
            }
        }
        left_out.dedup();
        (look, left_out)
    }

    /// Reads a file someone chose. It has to say what it is.
    fn import(text: &str) -> Result<(Look, Vec<String>), String> {
        if text.len() > LARGEST {
            return Err("That file is too large to be a look.".into());
        }
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "That file is not a look from Ace Rig.")?;
        if v["format"].as_str() != Some(FORMAT) || !v["parts"].is_object() {
            return Err("That file is not a look from Ace Rig.".into());
        }
        let version = v["version"].as_u64().filter(|n| *n > 0).ok_or("That look does not say which version it is.")?;
        let (mut look, mut left_out) = Look::read(&v);
        if version > VERSION {
            left_out.insert(0, "It was made with a newer Ace Rig, so parts of it may be missing.".into());
        }
        if look.name.is_empty() {
            look.name = "Imported look".into();
        }
        Ok((look, left_out))
    }
}

// ---------- ready-made looks ----------

/// id, name, what it is in a few words, and what differs from Windows' own.
type Ready = (&'static str, &'static str, &'static str, &'static [(&'static str, Plain)]);

const READY: [Ready; 4] = [
    // No glass here: buttons can only be drawn on a title bar of one colour.
    ("macos", "macOS", "Traffic lights, round corners and no line around windows.", &[
        ("corners.style", Plain::Word("round")),
        ("outline.active.line", Plain::Word("none")),
        ("outline.others.line", Plain::Word("none")),
        ("buttons.style", Plain::Word("traffic")),
        ("buttons.symbols", Plain::Word("hover")),
        ("buttons.inactive", Plain::Word("grey")),
        ("dock.style", Plain::Word("dock")),
    ]),
    ("windows", "Windows", "Everything as Windows has it.", &[]),
    ("linux", "Linux", "Dark title bars with round buttons, slightly round corners and a blue outline.", &[
        ("corners.style", Plain::Word("small")),
        ("outline.active.on", Plain::On),
        ("outline.active.colour", Plain::Word("#3584e4")),
        ("outline.active.thickness", Plain::Number(2)),
        ("outline.active.line", Plain::Word("none")),
        ("outline.others.on", Plain::On),
        ("outline.others.colour", Plain::Word("#5e5c64")),
        ("outline.others.line", Plain::Word("none")),
        ("title_bar.mode", Plain::Word("dark")),
        ("title_bar.colour", Plain::Word("#303030")),
        ("title_bar.text", Plain::Word("#ffffff")),
        ("buttons.style", Plain::Word("linux")),
    ]),
    ("pixel", "Ace Pixel", "Cassette buttons, square corners and a glowing outline from pink to cyan.", &[
        ("corners.style", Plain::Word("square")),
        ("outline.active.on", Plain::On),
        ("outline.active.colour", Plain::Word("#ff4fd8")),
        ("outline.active.fade_to", Plain::Word("#2ae8ff")),
        ("outline.active.thickness", Plain::Number(3)),
        ("outline.active.glow", Plain::Number(12)),
        ("outline.active.line", Plain::Word("none")),
        ("outline.others.on", Plain::On),
        ("outline.others.colour", Plain::Word("#55565e")),
        ("outline.others.thickness", Plain::Number(2)),
        ("outline.others.line", Plain::Word("none")),
        ("title_bar.mode", Plain::Word("dark")),
        ("title_bar.colour", Plain::Word("#1a1b1e")),
        ("title_bar.text", Plain::Word("#eeeef0")),
        ("buttons.style", Plain::Word("cassette")),
        ("dock.style", Plain::Word("slim")),
    ]),
];

fn ready(id: &str) -> Option<Look> {
    let r = READY.iter().find(|r| r.0 == id)?;
    let mut look = Look { name: r.1.into(), ..Look::default() };
    for (id, v) in r.3 {
        // A test sees to it that none is refused.
        let _ = look.set(id, &v.value());
    }
    Some(look)
}

// ---------- what windows are to look like ----------

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Paint {
    #[default]
    Windows,
    Nothing,
    Accent,
    Rgb([u8; 3]),
}

/// The edge of a window: Ace Rig's outline, and the thin line that is Windows' own.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Edge {
    pub on: bool,
    pub colour: Paint,
    pub fade_to: Paint,
    pub thickness: u32,
    pub glow: u32,
    /// Has the window's corners, not square ones.
    pub follow: bool,
    pub line: Paint,
}

/// A look as the thread that applies it wants it. The default changes nothing.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Dress {
    pub active: Edge,
    pub others: Edge,
    /// The numbers Windows has for these. None leaves them alone.
    pub corners: Option<u32>,
    pub dark: Option<bool>,
    pub backdrop: Option<u32>,
    pub title: Paint,
    pub text: Paint,
    /// None leaves Windows' own.
    pub buttons: Option<Buttons>,
    /// Programs to leave alone, as "name.exe".
    pub skip: Vec<String>,
}

impl Look {
    fn paint(&self, id: &str) -> Paint {
        match self.word(id) {
            WINDOWS => Paint::Windows,
            "none" => Paint::Nothing,
            "accent" => Paint::Accent,
            other => hex(other).map_or(Paint::Windows, Paint::Rgb),
        }
    }

    fn edge(&self, which: &str) -> Edge {
        let id = |f: &str| format!("outline.{which}.{f}");
        Edge {
            on: self.is_on(&id("on")),
            colour: self.paint(&id("colour")),
            fade_to: self.paint(&id("fade_to")),
            thickness: self.number(&id("thickness")),
            glow: self.number(&id("glow")),
            follow: self.is_on(&id("follow")),
            line: self.paint(&id("line")),
        }
    }

    fn buttons(&self) -> Option<Buttons> {
        Some(Buttons {
            kind: match self.word("buttons.style") {
                "cassette" => art::Kind::Cassette,
                "traffic" => art::Kind::Traffic,
                "linux" => art::Kind::Linux,
                "linux_plain" => art::Kind::LinuxPlain,
                _ => return None,
            },
            size: self.number("buttons.size"),
            on_hover: self.word("buttons.symbols") == "hover",
            colours: ["buttons.minimise", "buttons.maximise", "buttons.close"].map(|id| self.paint(id)),
            inactive: match self.word("buttons.inactive") {
                "faded" => Inactive::Faded,
                "grey" => Inactive::Grey,
                _ => Inactive::Same,
            },
        })
    }

    fn dress(&self, skip: &[String]) -> Dress {
        Dress {
            active: self.edge("active"),
            others: self.edge("others"),
            corners: match self.word("corners.style") {
                "square" => Some(1),
                "round" => Some(2),
                "small" => Some(3),
                _ => None,
            },
            dark: match self.word("title_bar.mode") {
                "dark" => Some(true),
                "light" => Some(false),
                _ => None,
            },
            backdrop: match self.word("glass.backdrop") {
                "none" => Some(1),
                "mica" => Some(2),
                "acrylic" => Some(3),
                "tabbed" => Some(4),
                _ => None,
            },
            title: self.paint("title_bar.colour"),
            text: self.paint("title_bar.text"),
            buttons: self.buttons(),
            skip: skip.to_vec(),
        }
    }
}

// ---------- saved choices ----------

#[derive(Clone, Debug, PartialEq)]
struct Saved {
    on: bool,
    /// What is set now.
    now: Look,
    /// The look it started from: the id of a ready-made one, or "mix:" and a name.
    chosen: String,
    mixes: Vec<Look>,
    skip: Vec<String>,
}

impl Default for Saved {
    fn default() -> Self {
        Saved { on: false, now: Look::default(), chosen: WINDOWS.into(), mixes: Vec::new(), skip: Vec::new() }
    }
}

const MIX: &str = "mix:";
const GONE: &str = "That look is not there any more.";

/// "Notepad" and "NOTEPAD.EXE" are both "notepad.exe". None for what is not a program's name.
fn program(name: &str) -> Option<String> {
    let name = name.trim().to_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name).trim_end();
    let fine = !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c));
    fine.then(|| format!("{name}.exe"))
}

impl Saved {
    fn write(&self) -> Value {
        json!({ "on": self.on, "now": self.now.write(), "chosen": self.chosen, "mixes": self.mixes.iter().map(Look::write).collect::<Vec<_>>(), "skip": self.skip })
    }

    fn read(v: &Value) -> Saved {
        let mut s = Saved { on: v["on"].as_bool().unwrap_or(false), now: Look::read(&v["now"]).0, ..Saved::default() };
        for m in v["mixes"].as_array().into_iter().flatten() {
            let (look, _) = Look::read(m);
            if s.free(&look.name, None).is_ok() {
                s.mixes.push(look);
            }
        }
        for p in v["skip"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(program) {
            if !s.skip.contains(&p) && s.skip.len() < MOST_PROGRAMS {
                s.skip.push(p);
            }
        }
        if let Some(c) = v["chosen"].as_str().filter(|c| s.look(c).is_some()) {
            s.chosen = c.into();
        }
        s
    }

    fn look(&self, id: &str) -> Option<Look> {
        match id.strip_prefix(MIX) {
            Some(name) => self.mixes.iter().find(|m| m.name == name).cloned(),
            None => ready(id),
        }
    }

    /// Whether a mix may have this name. `but` is one that is about to lose its own.
    fn free(&self, name: &str, but: Option<&str>) -> Result<(), String> {
        if but.is_none() && self.mixes.len() >= MOST_MIXES {
            return Err(format!("There is room for {MOST_MIXES} looks. Delete one first."));
        }
        if name.is_empty() {
            return Err("Give it a name with letters or numbers.".into());
        }
        let same = |other: &str| other.to_lowercase() == name.to_lowercase();
        if READY.iter().any(|r| same(r.1)) || self.mixes.iter().any(|m| Some(m.name.as_str()) != but && same(&m.name)) {
            return Err(format!("There is already a look called \"{name}\"."));
        }
        Ok(())
    }

    fn mix(&self, id: &str) -> Result<usize, String> {
        let name = id.strip_prefix(MIX).ok_or("The ready-made looks cannot be changed. Save your own mix instead.")?;
        self.mixes.iter().position(|m| m.name == name).ok_or(GONE.into())
    }

    fn choose(&mut self, id: &str) -> Result<(), String> {
        self.now = self.look(id).ok_or(GONE)?;
        self.chosen = id.into();
        self.on = true;
        Ok(())
    }

    /// Takes one part from another look, or leaves it as Windows has it.
    fn choose_part(&mut self, part: &str, from: &str) -> Result<(), String> {
        if !PARTS.iter().any(|p| p.0 == part && p.2) {
            return Err("That part cannot be changed yet.".into());
        }
        let from = self.look(from).ok_or(GONE)?;
        self.now.take_part(&from, part);
        self.on = true;
        Ok(())
    }

    fn change(&mut self, id: &str, v: &Value) -> Result<(), String> {
        if id == "on" {
            self.on = v.as_bool().ok_or("This setting is either on or off.")?;
            return Ok(());
        }
        if !PARTS.iter().any(|p| p.2 && id.split('.').next() == Some(p.0)) {
            return Err(format!("unknown setting: {id}"));
        }
        self.now.set(id, v)?;
        // A choice that does nothing until a second switch is found would only confuse.
        self.on = true;
        Ok(())
    }

    /// Keeps what is set now under a name. Its own name again replaces it.
    fn save(&mut self, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        let look = Look { name: name.clone(), ..self.now.clone() };
        if let Some(own) = self.mixes.iter_mut().find(|m| m.name == name) {
            *own = look;
        } else {
            self.free(&name, None)?;
            self.mixes.push(look);
        }
        self.chosen = format!("{MIX}{name}");
        self.now.name = name;
        Ok(())
    }

    fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let (i, name) = (self.mix(id)?, clean_name(name));
        self.free(&name, Some(&self.mixes[i].name))?;
        self.mixes[i].name = name.clone();
        if self.chosen == id {
            self.chosen = format!("{MIX}{name}");
            self.now.name = name;
        }
        Ok(())
    }

    /// Windows keep the look they have. Only the saved copy goes.
    fn delete(&mut self, id: &str) -> Result<(), String> {
        self.mixes.remove(self.mix(id)?);
        if self.chosen == id {
            self.chosen = WINDOWS.into();
        }
        Ok(())
    }

    /// Adds a look from a file to the list, without using it. Answers with what was left out.
    fn import(&mut self, text: &str) -> Result<Vec<String>, String> {
        let (mut look, left_out) = Look::import(text)?;
        let short: String = look.name.chars().take(LONGEST_NAME - 5).collect();
        let mut n = 1;
        while let Err(e) = self.free(&look.name, None) {
            n += 1;
            // Names run out only after the room for looks has.
            if self.mixes.len() >= MOST_MIXES {
                return Err(e);
            }
            look.name = format!("{} ({n})", short.trim_end());
        }
        self.mixes.push(look);
        Ok(left_out)
    }

    fn leave_alone(&mut self, name: &str, yes: bool) -> Result<(), String> {
        let p = program(name).ok_or("Type a program's name as Task Manager shows it, such as notepad.exe.")?;
        self.skip.retain(|s| *s != p);
        if yes {
            if self.skip.len() >= MOST_PROGRAMS {
                return Err(format!("There is room for {MOST_PROGRAMS} programs."));
            }
            self.skip.push(p);
            self.skip.sort();
        }
        Ok(())
    }

    /// Takes a look from elsewhere as what is set now. Whether looks are on at all, the saved
    /// mixes and the programs that are left alone stay as they are here.
    fn take(&mut self, v: &Value) -> Result<(), String> {
        if !is_one(v) {
            return Err("That is not a look from Ace Rig.".into());
        }
        self.now = Look { name: self.now.name.clone(), ..Look::read(v).0 };
        Ok(())
    }

    /// Back to nothing changed. Saved looks and the programs left alone stay.
    fn reset(&mut self) {
        *self = Saved { mixes: std::mem::take(&mut self.mixes), skip: std::mem::take(&mut self.skip), ..Saved::default() };
    }

    fn dress(&self) -> Dress {
        if self.on {
            self.now.dress(&self.skip)
        } else {
            Dress::default()
        }
    }
}

// ---------- the pages ----------

/// Why this Windows cannot do a setting, by the number of its build.
fn too_old(id: &str, build: u32) -> Option<String> {
    let (needs, words) = match id {
        "glass.backdrop" => (22621, "This needs Windows 11 version 22H2 or newer."),
        "corners.style" | "title_bar.colour" | "title_bar.text" | "outline.active.line" | "outline.others.line" => (22000, "This needs Windows 11."),
        "title_bar.mode" => (19041, "This needs a newer Windows."),
        _ => return None,
    };
    (build < needs).then(|| words.into())
}

fn board(look: &Look, build: u32) -> Vec<Control> {
    let mut out = Vec::new();
    for (start, group) in GROUPS {
        for f in FIELDS.iter().filter(|f| f.id.starts_with(start)) {
            // How an outline looks is only asked about while there is one.
            let is_detail = start.starts_with("outline.") && !f.id.ends_with(".on") && !f.id.ends_with(".line");
            if is_detail && !look.is_on(&format!("{start}on")) {
                continue;
            }
            if start == "buttons." && f.id != "buttons.style" && look.word("buttons.style") == WINDOWS {
                continue;
            }
            let choices = |words: Words| words.iter().map(|w| Choice { value: w.0.into(), label: w.1.into() }).collect();
            let kind = match &f.shape {
                Shape::Switch => Kind::Toggle,
                Shape::Number(lo, hi, step, unit) => Kind::Range { min: *lo as f64, max: *hi as f64, step: *step as f64, unit: (*unit).into() },
                Shape::Pick(words) => Kind::Choice { choices: choices(words) },
                Shape::Colour(words) => Kind::Colour { choices: choices(words) },
            };
            out.push(Control { id: f.id.into(), label: f.label.into(), help: f.help.into(), group: group.into(), kind, value: look.values[f.id].clone(), default: f.plain.value(), locked: too_old(f.id, build), confirm: false, needs: String::new() });
        }
    }
    out
}

#[derive(Serialize, Clone, Debug, PartialEq)]
struct Shown {
    id: String,
    name: String,
    words: String,
    values: BTreeMap<&'static str, Value>,
}

/// A part, and the look it is the same as now. Empty when it was set by hand.
#[derive(Serialize, Clone, Debug, PartialEq)]
struct Part {
    id: String,
    name: String,
    from: String,
}

/// Everything both pages show.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct State {
    on: bool,
    chosen: String,
    /// Something was changed since the look was chosen.
    changed: bool,
    looks: Vec<Shown>,
    mixes: Vec<Shown>,
    now: BTreeMap<&'static str, Value>,
    parts: Vec<Part>,
    controls: Vec<Control>,
    skip: Vec<String>,
    /// Programs with a window open that keep Windows' buttons for now, each with why.
    buttons_left: Vec<(String, String)>,
    /// What could not be done, in words.
    trouble: Option<String>,
}

fn show(s: &Saved, build: u32, trouble: Option<String>) -> State {
    let shown = |id: String, words: &str, l: Look| Shown { id, name: l.name, words: words.into(), values: l.values };
    let looks: Vec<Shown> = READY.iter().filter_map(|r| Some(shown(r.0.into(), r.2, ready(r.0)?))).collect();
    let mixes: Vec<Shown> = s.mixes.iter().map(|m| shown(format!("{MIX}{}", m.name), "", m.clone())).collect();
    let built = || PARTS.iter().filter(|p| p.2);
    let parts = built()
        .map(|(id, name, _)| {
            let mine = s.now.part(id);
            // Windows and the chosen look first, so that two alike are not mixed up.
            let from = [WINDOWS, s.chosen.as_str()].into_iter().chain(looks.iter().chain(&mixes).map(|l| l.id.as_str())).find(|l| s.look(l).is_some_and(|l| l.part(id) == mine));
            Part { id: (*id).into(), name: (*name).into(), from: from.unwrap_or_default().into() }
        })
        .collect();
    let changed = s.look(&s.chosen).is_none_or(|l| built().any(|p| l.part(p.0) != s.now.part(p.0)));
    State { on: s.on, chosen: s.chosen.clone(), changed, parts, looks, mixes, now: s.now.values.clone(), controls: board(&s.now, build), skip: s.skip.clone(), buttons_left: Vec::new(), trouble }
}

/// Writes a look to a new file in `folder` and answers with where. Never over another file.
fn export(folder: &Path, look: &Look) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("The look could not be saved to {}: {e}", folder.display());
    let text = serde_json::to_string_pretty(&look.write()).map_err(|e| e.to_string())?;
    for n in 1..100 {
        let more = if n == 1 { String::new() } else { format!(" ({n})") };
        // The words in front keep a name such as "con" from meaning something to Windows.
        let path = folder.join(format!("Ace Rig look - {}{more}.json", look.name));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => return f.write_all(text.as_bytes()).map(|_| path).map_err(fail),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(fail(e)),
        }
    }
    Err(format!("There are too many copies of that look in {}.", folder.display()))
}

// ---------- commands ----------

static SAVED: Mutex<Option<Saved>> = Mutex::new(None);
/// Why choices cannot be saved, if they cannot.
static BLOCKED: Mutex<Option<String>> = Mutex::new(None);

fn file() -> PathBuf {
    crate::data_dir().join("style.json")
}

/// Puts the saved look back on. Called once, after the window tools have started.
pub fn start() {
    let saved = match tools::read_saved::<Value>(&file()) {
        Ok(v) => Saved::read(&v),
        Err(e) => {
            tools::note(&format!("style: {e}"));
            *BLOCKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            Saved::default()
        }
    };
    let dress = saved.dress();
    *SAVED.lock().unwrap_or_else(|e| e.into_inner()) = Some(saved);
    if dress != Dress::default() {
        // Late is fine here: it is the look that was chosen.
        if let Err(e) = tools::dress(dress.clone(), dress) {
            tools::note(&format!("style: {e}"));
        }
    }
}

fn saved() -> Saved {
    SAVED.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

// ---------- for a whole setup ----------

/// Whether this is a look as `shared` writes one.
pub fn is_one(v: &Value) -> bool {
    v["parts"].is_object()
}

/// What is set now, as it goes into a setup: the look and nothing else. None before the window
/// tools have started.
pub fn shared() -> Option<Value> {
    SAVED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|s| Look { name: String::new(), ..s.now.clone() }.write())
}

/// Whether two looks set the same, whatever they are called.
pub fn same(a: &Value, b: &Value) -> bool {
    Look::read(a).0.values == Look::read(b).0.values
}

/// Takes the look of a setup as what is set now. It does not turn looks on.
pub fn take(v: &Value) -> Result<(), String> {
    change(|s| s.take(v))
}

fn state() -> State {
    State { buttons_left: tools::buttons_left(), ..show(&saved(), tools::build(), tools::dress_trouble()) }
}

/// Changes the choices: windows first, then the file, and neither if one of them fails.
fn change<T>(f: impl FnOnce(&mut Saved) -> Result<T, String>) -> Result<T, String> {
    let mut held = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    let old = held.clone().ok_or("The window tools have not started yet.")?;
    if let Some(why) = BLOCKED.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Err(why);
    }
    let mut new = old.clone();
    let answer = f(&mut new)?;
    if new.dress() != old.dress() {
        tools::dress(new.dress(), old.dress())?;
    }
    if let Err(e) = tools::write_saved(&file(), &new.write()) {
        let _ = tools::dress(old.dress(), old.dress());
        return Err(e);
    }
    *held = Some(new);
    Ok(answer)
}

async fn later<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

async fn changed(f: impl FnOnce(&mut Saved) -> Result<(), String> + Send + 'static) -> Result<State, String> {
    later(move || change(f).map(|_| state())).await
}

#[tauri::command]
pub async fn style_state(window: tauri::WebviewWindow) -> Result<State, String> {
    crate::only_main(&window)?;
    later(|| Ok(state())).await
}

/// "on", or a field of a look.
#[tauri::command]
pub async fn style_set(window: tauri::WebviewWindow, id: String, value: Value) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(move |s| s.change(&id, &value)).await
}

#[tauri::command]
pub async fn style_choose(window: tauri::WebviewWindow, id: String) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(move |s| s.choose(&id)).await
}

#[tauri::command]
pub async fn style_part(window: tauri::WebviewWindow, part: String, from: String) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(move |s| s.choose_part(&part, &from)).await
}

#[tauri::command]
pub async fn style_save(window: tauri::WebviewWindow, name: String) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(move |s| s.save(&name)).await
}

#[tauri::command]
pub async fn style_rename(window: tauri::WebviewWindow, id: String, name: String) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(move |s| s.rename(&id, &name)).await
}

#[tauri::command]
pub async fn style_delete(window: tauri::WebviewWindow, id: String) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(move |s| s.delete(&id)).await
}

/// Windows get back what they had.
#[tauri::command]
pub async fn style_reset(window: tauri::WebviewWindow) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(|s| {
        s.reset();
        Ok(())
    })
    .await
}

/// Answers with the new state and what was left out of the file.
#[tauri::command]
pub async fn style_import(window: tauri::WebviewWindow, text: String) -> Result<(State, Vec<String>), String> {
    crate::only_main(&window)?;
    later(move || change(|s| s.import(&text)).map(|left_out| (state(), left_out))).await
}

/// Writes a look to the Downloads folder and answers with the file. "" is what is set now.
#[tauri::command]
pub async fn style_export(window: tauri::WebviewWindow, app: tauri::AppHandle, id: String) -> Result<String, String> {
    crate::only_main(&window)?;
    use tauri::Manager;
    let folder = app.path().download_dir().map_err(|_| "Windows did not say where your Downloads folder is.")?;
    later(move || {
        let s = saved();
        let mut look = if id.is_empty() { s.now } else { s.look(&id).ok_or(GONE)? };
        if id.is_empty() {
            look.name = "My mix".into();
        }
        export(&folder, &look).map(|p| p.display().to_string())
    })
    .await
}

#[tauri::command]
pub async fn style_skip(window: tauri::WebviewWindow, name: String, skip: bool) -> Result<State, String> {
    crate::only_main(&window)?;
    changed(move |s| s.leave_alone(&name, skip)).await
}

/// The programs that have a window open, to choose from.
#[tauri::command]
pub async fn style_programs(window: tauri::WebviewWindow) -> Result<Vec<String>, String> {
    crate::only_main(&window)?;
    later(|| Ok(tools::programs())).await
}

/// A picture for the page. The pixels are red, green, blue and how solid, two hex digits each.
#[derive(Serialize)]
pub struct Picture {
    width: i32,
    height: i32,
    pixels: String,
}

/// The buttons a look would give a window, drawn as they are on windows. `values` are fields of
/// a look, `on` is the button under the pointer and `behind` the title bar's colour.
#[tauri::command]
pub async fn style_buttons(window: tauri::WebviewWindow, values: Map<String, Value>, scale: f32, active: bool, on: Option<usize>, down: bool, behind: [u8; 3]) -> Result<Option<Picture>, String> {
    crate::only_main(&window)?;
    Ok(picture(&values, scale, active, on, down, behind, tools::accent()))
}

fn picture(values: &Map<String, Value>, scale: f32, active: bool, on: Option<usize>, down: bool, behind: [u8; 3], accent: [u8; 3]) -> Option<Picture> {
    let mut look = Look::default();
    for (id, v) in values {
        let _ = look.set(id, v);
    }
    let buttons = look.buttons()?;
    let scale = if scale.is_finite() { scale.clamp(0.25, 4.0) } else { 1.0 };
    let p = |v: f32| (v * scale).round() as i32;
    let place = |from: f32, to: f32| Some((p(from), 0, p(to), p(30.0)));
    let mut states = [art::State::Rest; 3];
    if let Some(s) = on.and_then(|i| states.get_mut(i)) {
        *s = if down { art::State::Down } else { art::State::Hover };
    }
    let size = (p(140.0), p(30.0));
    let scene = art::Scene { size, scale, places: [place(0.0, 47.0), place(47.0, 93.0), place(93.0, 140.0)], states, restore: false, active, behind, accent };
    let mut pixels = String::with_capacity((size.0 * size.1 * 8) as usize);
    for px in art::draw(&buttons, &scene) {
        let a = px >> 24;
        let c = |shift: u32| if a == 0 { 0 } else { ((px >> shift & 255) * 255 / a).min(255) };
        pixels.push_str(&format!("{:02x}{:02x}{:02x}{a:02x}", c(16), c(8), c(0)));
    }
    Some(Picture { width: size.0, height: size.1, pixels })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn look(changes: &[(&str, Value)]) -> Look {
        let mut l = Look { name: "Mine".into(), ..Look::default() };
        changes.iter().for_each(|(id, v)| l.set(id, v).unwrap());
        l
    }

    #[test]
    fn everything_starts_off() {
        let s = Saved::default();
        assert!(!s.on && s.mixes.is_empty() && s.skip.is_empty());
        assert_eq!(s.dress(), Dress::default());
        let shown = show(&s, 26200, None);
        assert!(!shown.changed && shown.chosen == "windows");
        assert!(shown.controls.iter().all(|c| c.value == c.default && c.locked.is_none()));
        assert_eq!(Saved::read(&Value::Null), s, "no file yet");
        // Even switched on, a look of nothing but Windows' own leaves windows alone.
        let d = Saved { on: true, ..s }.dress();
        assert!(!d.active.on && !d.others.on && d.active.line == Paint::Windows && d.others.line == Paint::Windows);
        assert_eq!((d.corners, d.dark, d.backdrop, d.title, d.text), (None, None, None, Paint::Windows, Paint::Windows));
    }

    #[test]
    fn the_table_holds_together() {
        assert_eq!(FIELDS.iter().map(|f| f.id).collect::<BTreeSet<_>>().len(), FIELDS.len());
        for f in &FIELDS {
            assert_eq!(f.check(&f.plain.value()), Some(f.plain.value()), "{}", f.id);
            let built = PARTS.iter().find(|p| p.0 == f.part()).unwrap().2;
            assert_eq!(built, GROUPS.iter().any(|g| f.id.starts_with(g.0)), "{} is on the page if it is built", f.id);
        }
        let all = look(&[("outline.active.on", json!(true)), ("outline.others.on", json!(true)), ("buttons.style", json!("linux"))]);
        let built = FIELDS.iter().filter(|f| PARTS.iter().any(|p| p.0 == f.part() && p.2)).count();
        assert_eq!(board(&all, 26200).len(), built, "and every built one is there");
        assert_eq!(board(&Look::default(), 26200).len(), built - 16, "an outline that is off asks for no details, nor do Windows' own buttons");
    }

    #[test]
    fn older_windows_says_why_not() {
        let locked = |build| board(&Look::default(), build).into_iter().filter(|c| c.locked.is_some()).count();
        assert_eq!((locked(19045), locked(22000), locked(22621)), (6, 1, 0));
    }

    #[test]
    fn a_look_survives_being_written_and_read() {
        for id in READY.map(|r| r.0) {
            let l = ready(id).unwrap();
            let text = serde_json::to_string(&l.write()).unwrap();
            assert!(text.len() < 2048);
            assert_eq!(Look::import(&text), Ok((l, vec![])), "{id}");
        }
        let w = look(&[("outline.active.on", json!(true))]).write();
        assert_eq!((&w["format"], &w["version"]), (&json!("ace-rig-look"), &json!(1)));
        assert_eq!(w["parts"]["corners"], "windows", "a part left alone is one word");
        assert_eq!(w["parts"]["outline"]["active"]["on"], true);
    }

    #[test]
    fn one_bad_value_does_not_take_the_rest() {
        let (l, left_out) = Look::import(
            r##"{"format":"ace-rig-look","version":3,"name":"x","parts":{
                "corners":{"style":"squircle"},
                "outline":{"active":{"on":true,"colour":"red","thickness":900,"glow":"lots","fade_to":"#ABCDEF"},"others":7},
                "title_bar":["dark"], "glass":{"backdrop":"mica"}, "menu_bar":{"on":true}}}"##,
        )
        .unwrap();
        assert_eq!(l.word("corners.style"), "windows");
        assert_eq!((l.is_on("outline.active.on"), l.word("outline.active.colour"), l.number("outline.active.thickness"), l.number("outline.active.glow")), (true, "accent", 12, 0));
        assert_eq!(l.word("outline.active.fade_to"), "#abcdef");
        assert_eq!((l.word("title_bar.mode"), l.word("glass.backdrop")), ("windows", "mica"));
        assert_eq!(l.edge("others"), Look::default().edge("others"));
        for said in ["newer", "does not know: 1", "Corners, window corners", "Outlines, colour", "Outlines, glow", "Title bar: "] {
            assert!(left_out.iter().any(|l| l.contains(said)), "{said} in {left_out:?}");
        }
    }

    #[test]
    fn a_file_is_data_and_nothing_else() {
        for bad in ["", "null", "[]", "{}", "not json", r#"{"format":"other","version":1,"parts":{}}"#, r#"{"format":"ace-rig-look","parts":{}}"#, r#"{"format":"ace-rig-look","version":0,"parts":{}}"#, r#"{"format":"ace-rig-look","version":1}"#] {
            assert!(Look::import(bad).is_err(), "{bad}");
        }
        assert!(Look::import(&"[".repeat(60_000)).is_err(), "deeply nested");
        let good = serde_json::to_string(&look(&[]).write()).unwrap();
        assert!(Look::import(&format!("{good}{}", " ".repeat(LARGEST))).unwrap_err().contains("too large"));

        // Whatever is put where, nothing but the values from the lists comes through.
        for evil in [r"C:\Windows\System32\calc.exe", "https://example.com/x.png", "url(https://example.com)", "<script>alert(1)</script>", "red;background:url(x)", "#12345", "#12345g", "#1234567", "# 12345", "accent "] {
            let mut full = look(&[("outline.active.on", json!(true)), ("title_bar.mode", json!("dark")), ("glass.backdrop", json!("mica")), ("corners.style", json!("round")), ("buttons.style", json!("linux")), ("dock.style", json!("slim"))]).write();
            fn spoil(v: &mut Value, evil: &str) {
                match v {
                    Value::Object(m) => m.values_mut().for_each(|v| spoil(v, evil)),
                    v => *v = json!(evil),
                }
            }
            spoil(&mut full["parts"], evil);
            full["name"] = json!(evil);
            full["run"] = json!(evil);
            let (l, left_out) = Look::import(&full.to_string()).unwrap();
            assert_eq!(l.values, Look::default().values, "{evil}");
            assert!(left_out.len() >= PARTS.len());
            assert!(!l.name.contains(|c| r#"\/:<>.;#""#.contains(c)) && l.name.chars().count() <= LONGEST_NAME, "{}", l.name);
        }
        assert_eq!(clean_name("  Shane's\u{202e} mix\n(2) "), "Shane's mix (2)");
        assert_eq!(clean_name("../../.."), "");
    }

    #[test]
    fn the_ready_made_looks() {
        for (id, _, _, changes) in READY {
            let l = ready(id).unwrap();
            for (field, v) in changes {
                assert_eq!(l.values[field], v.value(), "{id} {field}");
            }
        }
        assert_eq!(ready("windows").unwrap().values, Look::default().values);
        let d = ready("macos").unwrap().dress(&[]);
        assert_eq!((d.corners, d.backdrop, d.active.on, d.active.line), (Some(2), None, false, Paint::Nothing));
        assert_eq!(d.buttons, Some(Buttons { kind: art::Kind::Traffic, size: 90, on_hover: true, colours: [Paint::Windows; 3], inactive: Inactive::Grey }));
        assert_eq!(["windows", "linux", "pixel"].map(|id| ready(id).unwrap().buttons().map(|b| b.kind)), [None, Some(art::Kind::Linux), Some(art::Kind::Cassette)]);
        // Drawn buttons need a title bar of one colour, so no ready-made look asks for both.
        assert!(READY.iter().all(|r| ready(r.0).is_some_and(|l| l.word("buttons.style") == WINDOWS || l.word("glass.backdrop") == WINDOWS)));
        let d = ready("linux").unwrap().dress(&[]);
        assert_eq!((d.corners, d.dark, d.title, d.active.colour), (Some(3), Some(true), Paint::Rgb([0x30; 3]), Paint::Rgb([0x35, 0x84, 0xe4])));
        let d = ready("pixel").unwrap().dress(&[]);
        assert_eq!((d.corners, d.active.glow, d.active.fade_to, d.others.thickness), (Some(1), 12, Paint::Rgb([0x2a, 0xe8, 0xff]), 2));
    }

    #[test]
    fn choosing_mixing_and_putting_back() {
        let mut s = Saved::default();
        s.choose("pixel").unwrap();
        assert!(s.on && !show(&s, 26200, None).changed);
        s.choose_part("corners", "macos").unwrap();
        assert_eq!(s.now.word("corners.style"), "round");
        assert_eq!(s.now.word("title_bar.colour"), "#1a1b1e", "the rest stays");
        let shown = show(&s, 26200, None);
        assert!(shown.changed);
        let from = |s: &State, id: &str| s.parts.iter().find(|p| p.id == id).unwrap().from.clone();
        assert_eq!((from(&shown, "corners"), from(&shown, "outline")), ("macos".into(), "pixel".into()));
        s.change("outline.active.glow", &json!(4)).unwrap();
        assert_eq!(from(&show(&s, 26200, None), "outline"), "", "set by hand");
        s.choose_part("outline", "windows").unwrap();
        assert!(!s.dress().active.on);
        assert_eq!(from(&show(&s, 26200, None), "outline"), "windows");
        for (part, look) in [("dock", "macos"), ("nope", "macos"), ("corners", "nope"), ("corners", "mix:nope")] {
            assert!(s.choose_part(part, look).is_err());
        }
        for (id, v) in [("dock.style", json!("slim")), ("buttons.style", json!("round")), ("buttons.close", json!("red")), ("corners", json!("round")), ("corners.style", json!("oval")), ("on", json!(1)), ("nope", json!(true))] {
            assert!(s.change(id, &v).is_err(), "{id}");
        }
        s.change("on", &json!(false)).unwrap();
        assert_eq!(s.dress(), Dress::default());
        assert_eq!(s.now.word("corners.style"), "round", "off, but remembered");
        s.change("corners.style", &json!("square")).unwrap();
        assert!(s.on, "a choice turns it on");
        s.save("Kept").unwrap();
        s.leave_alone("notepad", true).unwrap();
        s.reset();
        assert_eq!((s.dress(), s.now.clone(), s.mixes.len(), s.skip.len()), (Dress::default(), Look::default(), 1, 1));
    }

    #[test]
    fn saving_renaming_and_deleting_a_mix() {
        let mut s = Saved::default();
        s.choose("linux").unwrap();
        s.change("corners.style", &json!("square")).unwrap();
        s.save("My / mix").unwrap();
        assert_eq!((s.chosen.as_str(), show(&s, 26200, None).changed), ("mix:My mix", false));
        for taken in ["macOS", "WINDOWS", "my MIX", "", "///"] {
            assert!(s.save(taken).is_err(), "{taken}");
        }
        s.change("glass.backdrop", &json!("mica")).unwrap();
        s.save("My mix").unwrap();
        assert_eq!((s.mixes.len(), s.mixes[0].word("glass.backdrop")), (1, "mica"));
        s.rename("mix:My mix", "my mix").unwrap();
        s.rename("mix:my mix", "Other").unwrap();
        assert_eq!(s.chosen, "mix:Other");
        assert!(s.rename("mix:My mix", "x").is_err() && s.rename("macos", "x").is_err() && s.delete("macos").is_err());
        assert_eq!(Saved::read(&serde_json::from_str(&s.write().to_string()).unwrap()), s, "saved and read again");
        s.delete("mix:Other").unwrap();
        assert!(s.mixes.is_empty() && s.now.word("glass.backdrop") == "mica", "windows keep the look");
        assert_eq!(s.look(&s.chosen), ready("windows"));
    }

    #[test]
    fn importing_only_adds_to_the_list() {
        let mut s = Saved::default();
        let text = ready("pixel").unwrap().write().to_string();
        for _ in 0..3 {
            assert_eq!(s.import(&text), Ok(vec![]));
        }
        assert_eq!(s.mixes.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Ace Pixel (2)", "Ace Pixel (3)", "Ace Pixel (4)"]);
        assert!(!s.on && s.dress() == Dress::default(), "nothing changes until it is chosen");
        s.choose("mix:Ace Pixel (3)").unwrap();
        assert_eq!((s.now.word("buttons.style"), s.now.word("dock.style")), ("cassette", "slim"), "the dock is kept for a version that can do it");
        while s.mixes.len() < MOST_MIXES {
            s.import(&text).unwrap();
        }
        assert!(s.import(&text).unwrap_err().contains("room"));
        assert!(s.save("One more").unwrap_err().contains("room"));
    }

    #[test]
    fn a_damaged_file_of_choices_is_cleaned() {
        let good = ready("linux").unwrap().write();
        let mut nameless = good.clone();
        nameless["name"] = json!("..");
        let v = json!({ "on": "yes", "now": good, "chosen": "mix:gone", "mixes": [5, nameless, look(&[]).write(), look(&[]).write()], "skip": ["Notepad", "notepad.EXE", 4, r"C:\x.exe", ""] });
        let s = Saved::read(&v);
        assert_eq!((s.on, s.chosen.as_str(), s.mixes.len()), (false, "windows", 1));
        assert_eq!(s.now.word("title_bar.colour"), "#303030");
        assert_eq!(s.skip, ["notepad.exe"]);
    }

    #[test]
    fn buttons_from_before_they_could_be_drawn() {
        // Files of the first version had only the style.
        let (l, left_out) = Look::import(r#"{"format":"ace-rig-look","version":1,"name":"x","parts":{"buttons":{"style":"linux"}}}"#).unwrap();
        assert!(left_out.is_empty());
        assert_eq!(l.buttons(), Some(Buttons { kind: art::Kind::Linux, size: 90, on_hover: false, colours: [Paint::Windows; 3], inactive: Inactive::Faded }));
        let l = look(&[("buttons.style", json!("cassette")), ("buttons.close", json!("#102030")), ("buttons.size", json!(7))]);
        let b = l.buttons().unwrap();
        assert_eq!((b.size, b.colours), (60, [Paint::Windows, Paint::Windows, Paint::Rgb([0x10, 0x20, 0x30])]));
    }

    #[test]
    fn the_picture_for_the_page() {
        let values = |v: Value| v.as_object().unwrap().clone();
        let of = |v: Value, scale| picture(&values(v), scale, true, Some(9), false, [0x20; 3], [0; 3]);
        assert!(of(json!({ "buttons.style": "windows" }), 1.0).is_none());
        let p = of(json!({ "buttons.style": "traffic", "nope": 1, "buttons.size": "x" }), 1.5).unwrap();
        assert_eq!((p.width, p.height, p.pixels.len()), (210, 45, 210 * 45 * 8));
        assert!(of(json!({ "buttons.style": "linux" }), f32::NAN).is_some_and(|p| p.width == 140));
    }

    #[test]
    fn programs_to_leave_alone() {
        let mut s = Saved::default();
        s.leave_alone(" Photoshop.EXE ", true).unwrap();
        s.leave_alone("code", true).unwrap();
        s.leave_alone("photoshop", true).unwrap();
        assert_eq!(s.skip, ["code.exe", "photoshop.exe"]);
        for bad in ["", ".exe", r"C:\a.exe", "a/b", "a\nb", &"x".repeat(200)] {
            assert!(s.leave_alone(bad, true).is_err(), "{bad}");
        }
        s.leave_alone("Code.exe", false).unwrap();
        s.on = true;
        assert_eq!(s.dress().skip, ["photoshop.exe"]);
    }

    #[test]
    fn exporting_never_writes_over_a_file() {
        let dir = std::env::temp_dir().join(format!("acerig-style-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let l = Look { name: "con".into(), ..ready("linux").unwrap() };
        let (a, b) = (export(&dir, &l).unwrap(), export(&dir, &l).unwrap());
        assert_eq!((a.file_name().unwrap().to_str(), b.file_name().unwrap().to_str()), (Some("Ace Rig look - con.json"), Some("Ace Rig look - con (2).json")));
        assert_eq!(Look::import(&std::fs::read_to_string(&a).unwrap()), Ok((l.clone(), vec![])));
        assert!(export(&dir.join("missing"), &l).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
