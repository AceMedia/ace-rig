//! The Colours page: colours kept for the picker, Ace Rig's own accent, and the few colours of
//! Windows that one user can set.
//!
//! Before a colour of Windows is changed for the first time, what was there is written down,
//! including "nothing", and undo puts exactly that back. The note stays until everything in it
//! has been put back. Nothing is put back over a colour that somebody chose since.
//!
//! When the colour is no longer the one set here at the next change, undo goes back to the one
//! found then. What was there before Ace Rig is kept as well, as a second choice.

use crate::colour::{contrast, Colour, Fill};
use crate::controls::{Choice, Control, Kind};
use crate::reg::{Data, Reg, Root};
use crate::windows_tools::{read_saved, unreadable, write_saved};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// ---------- colours kept for the picker ----------

const MOST_SAVED: usize = 48;
const MOST_RECENT: usize = 12;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Kept {
    #[serde(deserialize_with = "those_that_are")]
    saved: Vec<Fill>,
    #[serde(deserialize_with = "those_that_are")]
    recent: Vec<Fill>,
}

/// One entry that makes no sense does not take the others along.
fn those_that_are<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Fill>, D::Error> {
    let list = Value::deserialize(d)?;
    Ok(list.as_array().map(|l| l.iter().filter_map(Fill::read).collect()).unwrap_or_default())
}

impl Kept {
    fn save(&mut self, list: &[Value]) -> Result<(), String> {
        if list.len() > MOST_SAVED {
            return Err(format!("There is room for {MOST_SAVED} saved colours. Remove one first."));
        }
        let mut new: Vec<Fill> = Vec::new();
        for v in list {
            let f = Fill::read(v).ok_or("That is not a colour.")?;
            if !new.contains(&f) {
                new.push(f);
            }
        }
        self.saved = new;
        Ok(())
    }

    /// Adds colours from elsewhere to the saved ones, as far as there is room, and says how
    /// many. What is not a colour is passed over.
    fn add(&mut self, list: &Value) -> usize {
        let mut added = 0;
        for f in list.as_array().into_iter().flatten().filter_map(Fill::read) {
            if self.saved.len() < MOST_SAVED && !self.saved.contains(&f) {
                self.saved.push(f);
                added += 1;
            }
        }
        added
    }

    fn used(&mut self, v: &Value) -> Result<(), String> {
        let f = Fill::read(v).ok_or("That is not a colour.")?;
        self.recent.retain(|r| *r != f);
        self.recent.insert(0, f);
        self.recent.truncate(MOST_RECENT);
        Ok(())
    }
}

// ---------- the colours of Windows ----------

const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const DESKTOP: &str = r"Control Panel\Desktop";
const COLOURS: &str = r"Control Panel\Colors";
const AUTO: (&str, &str) = (DESKTOP, "AutoColorization");
/// Everywhere Windows keeps the accent.
const ACCENT_PLACES: [(&str, &str); 7] = [AUTO, (ACCENT, "AccentPalette"), (ACCENT, "AccentColorMenu"), (ACCENT, "StartColorMenu"), (DWM, "AccentColor"), (DWM, "ColorizationColor"), (DWM, "ColorizationAfterglow")];

const LOST: &str = "Ace Rig could not read its note of the colours you had before, so it cannot put them back. It changes no colour of Windows until you say so. If you go on, the colours you have now are the ones it goes back to. The old note is kept.";
const ODD: &str = "Windows keeps this colour in a way Ace Rig does not know, so it was left alone.";

/// The parts that are not in the registry.
pub trait Live {
    /// The plain colour behind the wallpaper.
    fn desktop(&self) -> Option<[u8; 3]>;
    fn set_desktop(&self, c: [u8; 3]) -> Result<(), String>;
    /// One of the colours older programs draw with, by Windows' number for it.
    fn system(&self, which: i32) -> [u8; 3];
    fn set_system(&self, colours: &[(i32, [u8; 3])]) -> Result<(), String>;
    /// Tells running programs that the colours changed.
    fn announce(&self);
}

const HIGHLIGHT: i32 = 13;
const HIGHLIGHT_TEXT: i32 = 14;
const HOT: i32 = 26;

/// One place a colour is kept, and what was or is in it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
enum Place {
    Value { key: String, name: String, data: Option<Data> },
    Desktop([u8; 3]),
    System(i32, [u8; 3]),
}

impl Place {
    /// The same place, whatever is in it.
    fn is(&self, other: &Place) -> bool {
        match (self, other) {
            (Place::Value { key: k, name: n, .. }, Place::Value { key, name, .. }) => k == key && n == name,
            (Place::System(a, _), Place::System(b, _)) => a == b,
            (a, b) => matches!((a, b), (Place::Desktop(_), Place::Desktop(_))),
        }
    }

    /// One that is only different when somebody chose another colour. Windows may rewrite the
    /// other places in its own way at any time.
    fn tells(&self) -> bool {
        matches!(self, Place::Value { name, .. } if ["AccentColor", AUTO.1, "Hilight", "HotTrackingColor"].contains(&name.as_str())) || matches!(self, Place::Desktop(_))
    }

    fn is_known(&self) -> bool {
        !matches!(self, Place::Value { data: Some(Data::Other), .. })
    }

    fn is_auto(&self) -> bool {
        matches!(self, Place::Value { name, data: Some(Data::Num(1)), .. } if name == AUTO.1)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Change {
    /// What undo goes back to: what was there before Ace Rig's first change, or what somebody
    /// chose since.
    was: Vec<Place>,
    ours: Vec<Place>,
    /// Also from here: what the places held while they were being written, or what Windows made
    /// of it once it was told.
    #[serde(default)]
    also: Vec<Place>,
    /// What was there before Ace Rig's first change, when `was` is something later.
    #[serde(default)]
    first: Vec<Place>,
}

impl Change {
    /// Whether `p`, one of the places as they are `now`, holds what came from here.
    fn is_ours(&self, p: &Place, now: &[Place]) -> bool {
        let from_here = |p: &Place| self.ours.contains(p) || self.also.contains(p);
        // Left to Windows, it writes the other places by itself.
        from_here(p) || (p.is_known() && now.iter().any(|a| a.is_auto() && from_here(a)))
    }

    /// Whether the colour is neither the one set here nor the one to go back to. `now` is what is
    /// in the places of `was`, here and below.
    fn another_was_chosen(&self, now: &[Place]) -> bool {
        now.iter().zip(&self.was).any(|(p, was)| p != was && p.tells() && !self.is_ours(p, now))
    }

    /// What to put back: nothing when another colour was chosen since, and otherwise every place,
    /// also one that Windows wrote again in its own way.
    fn to_put_back(&self, now: &[Place]) -> Vec<Place> {
        if self.another_was_chosen(now) {
            return Vec::new();
        }
        now.iter().zip(&self.was).filter(|(p, was)| p != was).map(|(_, was)| was.clone()).collect()
    }

    /// What was there before Ace Rig.
    fn before_us(&self) -> &[Place] {
        if self.first.is_empty() { &self.was } else { &self.first }
    }
}

type Memory = BTreeMap<String, Change>;

/// (id, label, help)
const FIELDS: [(&str, &str, &str); 4] = [
    ("accent", "Accent colour", "On keys, switches and links in Windows and many apps. Also on Start, the taskbar and title bars if you turned that on in Windows Settings. Apps that are open may need restarting."),
    ("desktop", "Behind the wallpaper", "The plain colour of the desktop. Seen where a picture leaves room, or with no picture at all."),
    ("selection", "Selected text and items", "In older programs, such as those with classic menus and lists. The text on it turns black or white so that it can be read."),
    ("selection_box", "Selection box and links", "The box you draw around files on the desktop, after you sign in again. Links in some older programs too."),
];

/// What the page says cannot be done, so that nobody has to look for it.
const CANNOT: [&str; 5] = [
    "The taskbar and Start on their own: Windows gives them the accent colour or its own light or dark.",
    "The backgrounds of Windows' light and dark themes. Contrast themes in Windows Settings can change them, along with everything else.",
    "The sign-in screen. It takes its colour from the accent.",
    "The colours inside apps, unless the app follows the accent colour.",
    "Any colour for other people who use this PC. Ace Rig only changes yours.",
];

fn bgr(c: [u8; 3]) -> u32 {
    0xff00_0000 | (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32
}

fn from_bgr(v: u32) -> [u8; 3] {
    [v as u8, (v >> 8) as u8, (v >> 16) as u8]
}

/// Windows' eight shades of an accent: three lighter, itself, three darker, and one more of
/// its own that is kept as it was.
fn palette(c: [u8; 3], last: [u8; 4]) -> Vec<u8> {
    let mix = |to: u8, part: f32| c.map(|v| (v as f32 + (to as f32 - v as f32) * part).round() as u8);
    let shades = [mix(255, 0.65), mix(255, 0.46), mix(255, 0.26), c, mix(0, 0.26), mix(0, 0.45), mix(0, 0.68)];
    shades.iter().flat_map(|s| [s[0], s[1], s[2], 0]).chain(last).collect()
}

fn text(c: [u8; 3]) -> Data {
    Data::Text(format!("{} {} {}", c[0], c[1], c[2]))
}

fn ink_on(c: [u8; 3]) -> [u8; 3] {
    if contrast([255; 3], c) >= 4.5 { [255; 3] } else { [0; 3] }
}

struct Colours<'a> {
    reg: &'a dyn Reg,
    live: &'a dyn Live,
    file: PathBuf,
}

impl Colours<'_> {
    fn memory(&self) -> Result<Memory, String> {
        read_saved(&self.file)
    }

    /// Why nothing may be changed for now. Reading the note first is what moves one that makes no
    /// sense aside.
    fn blocked(&self) -> Result<Option<&'static str>, String> {
        self.memory()?;
        Ok((!unreadable(&self.file)?.is_empty()).then_some(LOST))
    }

    /// The user goes on without the old note. It gets another name and is not deleted.
    fn go_on(&self) -> Result<(), String> {
        for old in unreadable(&self.file)? {
            let name = old.file_name().unwrap_or_default().to_string_lossy().replacen(".unreadable-", ".given-up-", 1);
            std::fs::rename(&old, old.with_file_name(name)).map_err(|e| format!("The old note could not be renamed: {e}"))?;
        }
        Ok(())
    }

    /// What is in the same places now.
    fn now(&self, places: &[Place]) -> Vec<Place> {
        places
            .iter()
            .map(|p| match p {
                Place::Value { key, name, .. } => Place::Value { key: key.clone(), name: name.clone(), data: self.reg.get(Root::User, key, name) },
                Place::Desktop(old) => Place::Desktop(self.live.desktop().unwrap_or(*old)),
                Place::System(which, _) => Place::System(*which, self.live.system(*which)),
            })
            .collect()
    }

    fn put(&self, places: &[Place]) -> Result<(), String> {
        for p in places {
            match p {
                Place::Value { key, name, data: Some(d) } => self.reg.set(key, name, d)?,
                Place::Value { key, name, data: None } => self.reg.remove(key, name)?,
                Place::Desktop(c) => self.live.set_desktop(*c)?,
                Place::System(..) => {}
            }
        }
        // Together, so that text and what it is on never differ by a step.
        let system: Vec<(i32, [u8; 3])> = places.iter().filter_map(|p| if let Place::System(n, c) = p { Some((*n, *c)) } else { None }).collect();
        if system.is_empty() { Ok(()) } else { self.live.set_system(&system) }
    }

    fn read(&self, id: &str) -> Value {
        let colour = |c: [u8; 3]| json!(Colour::rgb(c).write());
        match id {
            "accent" if self.reg.num(Root::User, AUTO.0, AUTO.1) == Some(1) => json!("auto"),
            "accent" => self.reg.num(Root::User, DWM, "AccentColor").map_or(Value::Null, |v| colour(from_bgr(v))),
            "desktop" => self.live.desktop().map_or(Value::Null, colour),
            "selection" => colour(self.live.system(HIGHLIGHT)),
            "selection_box" => colour(self.live.system(HOT)),
            _ => Value::Null,
        }
    }

    /// Everything that has to be written for this choice.
    fn wanted(&self, id: &str, v: &str) -> Result<Vec<Place>, String> {
        let value = |key: &str, name: &str, d: Data| Place::Value { key: key.into(), name: name.into(), data: Some(d) };
        if (id, v) == ("accent", "auto") {
            return Ok(vec![value(AUTO.0, AUTO.1, Data::Num(1))]);
        }
        // Windows' own colours are solid.
        let c = Colour::read(v).filter(|c| c.0[3] == 255).ok_or("That is not a solid colour.")?.parts();
        Ok(match id {
            "accent" => {
                let last = match self.reg.get(Root::User, ACCENT, "AccentPalette") {
                    Some(Data::Bytes(b)) if b.len() == 32 => [b[28], b[29], b[30], b[31]],
                    None => [0xf7, 0x63, 0x0c, 0],
                    _ => return Err(ODD.into()),
                };
                let shades = palette(c, last);
                let start = [shades[16], shades[17], shades[18]];
                let argb = 0xc400_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
                vec![
                    // First: with this on, Windows would choose again by itself.
                    value(AUTO.0, AUTO.1, Data::Num(0)),
                    value(ACCENT, "AccentPalette", Data::Bytes(shades)),
                    value(ACCENT, "AccentColorMenu", Data::Num(bgr(c))),
                    value(ACCENT, "StartColorMenu", Data::Num(bgr(start))),
                    value(DWM, "AccentColor", Data::Num(bgr(c))),
                    value(DWM, "ColorizationColor", Data::Num(argb)),
                    value(DWM, "ColorizationAfterglow", Data::Num(argb)),
                ]
            }
            "desktop" => vec![Place::Desktop(c)],
            "selection" => vec![value(COLOURS, "Hilight", text(c)), value(COLOURS, "HilightText", text(ink_on(c))), Place::System(HIGHLIGHT, c), Place::System(HIGHLIGHT_TEXT, ink_on(c))],
            "selection_box" => vec![value(COLOURS, "HotTrackingColor", text(c)), Place::System(HOT, c)],
            _ => return Err("Ace Rig does not know that colour.".into()),
        })
    }

    /// Puts each back that it can, even when Windows refuses another.
    fn put_all(&self, places: &[Place]) -> Result<(), String> {
        let (system, others): (Vec<Place>, Vec<Place>) = places.iter().cloned().partition(|p| matches!(p, Place::System(..)));
        let mut answers: Vec<Result<(), String>> = others.iter().map(|p| self.put(std::slice::from_ref(p))).collect();
        answers.push(self.put(&system));
        answers.into_iter().collect()
    }

    fn set(&self, id: &str, v: &str) -> Result<(), String> {
        let want = self.wanted(id, v)?;
        if let Some(why) = self.blocked()? {
            return Err(why.into());
        }
        let old = self.memory()?;
        let mut memory = old.clone();
        let all: Vec<Place> = match id {
            // All of them, also when only one is written: Windows then writes the others.
            "accent" => ACCENT_PLACES.map(|(key, name)| Place::Value { key: key.into(), name: name.into(), data: None }).into(),
            _ => want.clone(),
        };
        let before = self.now(&all);
        if !before.iter().all(Place::is_known) {
            return Err(ODD.into());
        }
        let earlier = memory.remove(id);
        let still_ours = earlier.as_ref().is_some_and(|c| !c.to_put_back(&self.now(&c.was)).is_empty());
        // The first change is the one to go back to. A place that is new to it is added.
        // Another one that was chosen since, by whomever, takes its place, and the first is kept
        // beside it.
        let (mut was, mut first) = match earlier {
            Some(c) if c.another_was_chosen(&self.now(&c.was)) => (self.now(&c.was), c.before_us().to_vec()),
            Some(c) => (c.was, c.first),
            None => (Vec::new(), Vec::new()),
        };
        let keep_first = !first.is_empty();
        for p in &before {
            if !was.iter().any(|w| w.is(p)) {
                was.push(p.clone());
            }
            if keep_first && !first.iter().any(|w| w.is(p)) {
                first.push(p.clone());
            }
        }
        if first == was {
            first.clear();
        }
        // Written down before anything changes. If that fails, nothing has. Should Ace Rig end
        // halfway, some places hold the new colour and some still what they held before.
        let also = if still_ours { before.clone() } else { Vec::new() };
        memory.insert(id.into(), Change { was: was.clone(), ours: want.clone(), also, first: first.clone() });
        write_saved(&self.file, &memory)?;
        if let Err(e) = self.put(&want) {
            let _ = self.put_all(&before);
            // The new note stays for as long as anything of it is left to put back.
            if self.now(&all) == before {
                let _ = write_saved(&self.file, &old);
            }
            self.live.announce();
            return Err(e);
        }
        // Windows may round a colour. What it says now is what "ours" looks like.
        let ours = self.now(&was);
        memory.insert(id.into(), Change { was: was.clone(), ours: ours.clone(), also: Vec::new(), first: first.clone() });
        write_saved(&self.file, &memory)?;
        self.live.announce();
        // Told of the colour, Windows may write some of the places again in its own way.
        let after = self.now(&was);
        if after != ours && after.iter().zip(&ours).all(|(a, o)| a == o || !a.tells()) {
            let also = after.into_iter().filter(Place::is_known).collect();
            memory.insert(id.into(), Change { was, ours, also, first });
            write_saved(&self.file, &memory)?;
        }
        Ok(())
    }

    fn undo(&self, id: &str) -> Result<(), String> {
        let mut memory = self.memory()?;
        let Some(c) = memory.get(id) else { return Ok(()) };
        let back = c.to_put_back(&self.now(&c.was));
        let done = self.put_all(&back);
        // Before Windows is told, which may make it write some of them again.
        let all_back = self.now(&c.was) == c.was;
        if !back.is_empty() {
            self.live.announce();
        }
        done?;
        // While there is something older to go back to, the note stays.
        if all_back && c.first.is_empty() {
            memory.remove(id);
            write_saved(&self.file, &memory)?;
        }
        Ok(())
    }

    /// Back to what was there before Ace Rig, whatever is there now.
    fn undo_all(&self, id: &str) -> Result<(), String> {
        let mut memory = self.memory()?;
        let Some(c) = memory.get(id) else { return Ok(()) };
        let first = c.before_us();
        let done = self.put_all(first);
        let all_back = self.now(first) == first;
        self.live.announce();
        done?;
        if all_back {
            memory.remove(id);
            write_saved(&self.file, &memory)?;
        }
        Ok(())
    }

    /// The colours from before Ace Rig that undo does not go back to, by id: "auto", a colour, or
    /// null for none.
    fn older(&self) -> Result<BTreeMap<String, Value>, String> {
        let is_older = |c: &Change| {
            let first = c.before_us();
            // Undo does the same as long as there is only one to go back to.
            self.now(first) != first && (!c.first.is_empty() || c.to_put_back(&self.now(&c.was)).is_empty())
        };
        let colour = |c: &Change| {
            let first = c.before_us();
            if first.iter().any(Place::is_auto) {
                return json!("auto");
            }
            let rgb = first.iter().find_map(|p| match p {
                Place::Value { name, data: Some(Data::Num(n)), .. } if name == "AccentColor" => Some(from_bgr(*n)),
                Place::Desktop(c) => Some(*c),
                Place::System(which, c) if *which != HIGHLIGHT_TEXT => Some(*c),
                _ => None,
            });
            rgb.map_or(Value::Null, |c| json!(Colour::rgb(c).write()))
        };
        Ok(self.memory()?.into_iter().filter(|(_, c)| is_older(c)).map(|(id, c)| (id, colour(&c))).collect())
    }
    /// Those that can be put back: changed here, and not changed by anyone since.
    fn changed(&self) -> Result<Vec<String>, String> {
        Ok(self.memory()?.into_iter().filter(|(_, c)| !c.to_put_back(&self.now(&c.was)).is_empty()).map(|(id, _)| id).collect())
    }

    fn board(&self) -> Vec<Control> {
        FIELDS
            .iter()
            .map(|(id, label, help)| {
                let value = self.read(id);
                let auto = Choice { value: "auto".into(), label: "From the wallpaper".into() };
                Control {
                    id: (*id).into(),
                    label: (*label).into(),
                    help: (*help).into(),
                    group: "Windows' own colours".into(),
                    kind: Kind::Colour { choices: if *id == "accent" { vec![auto] } else { Vec::new() } },
                    locked: (*id == "desktop" && value.is_null()).then(|| "Windows did not say what it is.".into()),
                    value,
                    default: Value::Null,
                    confirm: false,
                    needs: String::new(),
                }
            })
            .collect()
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct WindowsColours {
    controls: Vec<Control>,
    changed: Vec<String>,
    older: BTreeMap<String, Value>,
    /// Why nothing may be changed until the user says so.
    blocked: Option<&'static str>,
    cannot: [&'static str; 5],
}

// ---------- commands ----------

/// One change at a time: each reads a file, changes it and writes it back.
static BUSY: Mutex<()> = Mutex::new(());

fn file() -> PathBuf {
    crate::data_dir().join("colours.json")
}

async fn later<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        f()
    })
    .await
    .map_err(|e| e.to_string())?
}

fn keep(path: &Path, f: impl FnOnce(&mut Kept) -> Result<(), String>) -> Result<Kept, String> {
    let mut k: Kept = read_saved(path)?;
    f(&mut k)?;
    write_saved(path, &k)?;
    Ok(k)
}

/// The saved colours, as they go into a setup. The recent ones are a history and stay.
pub fn shared() -> Result<Vec<Value>, String> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    Ok(read_saved::<Kept>(&file())?.saved.iter().map(Fill::write).collect())
}

/// How many of the colours in `list` are not among `now`, counting only what there is room for.
pub fn adds(now: &[Value], list: &Value) -> usize {
    let mut k = Kept::default();
    k.add(&Value::Array(now.to_vec()));
    k.add(list)
}

/// Adds the colours of a setup to the saved ones. None is taken away.
pub fn take(list: &Value) -> Result<(), String> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    keep(&file(), |k| {
        k.add(list);
        Ok(())
    })
    .map(|_| ())
}

/// Makes the saved colours this list again, for undoing `take`.
pub fn put_back(list: &[Value]) -> Result<(), String> {
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    keep(&file(), |k| k.save(list)).map(|_| ())
}

#[tauri::command]
pub async fn colours_kept(window: tauri::WebviewWindow) -> Result<Kept, String> {
    crate::only_main(&window)?;
    later(|| read_saved(&file())).await
}

/// The whole list of saved colours, in order.
#[tauri::command]
pub async fn colours_save(window: tauri::WebviewWindow, saved: Vec<Value>) -> Result<Kept, String> {
    crate::only_main(&window)?;
    later(move || keep(&file(), |k| k.save(&saved))).await
}

/// A colour was chosen, so it goes to the front of the recent ones.
#[tauri::command]
pub async fn colours_used(window: tauri::WebviewWindow, value: Value) -> Result<Kept, String> {
    crate::only_main(&window)?;
    later(move || keep(&file(), |k| k.used(&value))).await
}

/// Lets the user point at a colour on the screen. None when they changed their mind.
#[tauri::command]
pub async fn colour_pick(window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    crate::only_main(&window)?;
    let c = tauri::async_runtime::spawn_blocking(crate::eyedropper::pick).await.map_err(|e| e.to_string())??;
    Ok(c.map(|c| Colour::rgb(c).write()))
}

/// Windows' accent now, for a preview or for whatever follows it.
#[tauri::command]
pub fn colour_accent() -> String {
    Colour::rgb(crate::windows_tools::accent()).write()
}

/// The accent chosen for Ace Rig: "" for its own, "windows", or a colour.
pub fn tidy(accent: &str) -> String {
    match accent {
        "windows" => accent.into(),
        other => Colour::read(other).filter(|c| c.0[3] == 255).map_or(String::new(), Colour::write),
    }
}

/// That accent as a colour. None: Ace Rig's own.
pub fn own_accent(accent: &str) -> Option<[u8; 3]> {
    match accent {
        "windows" => Some(crate::windows_tools::accent()),
        other => Colour::read(other).map(Colour::parts),
    }
}

/// The same for a page, "" for Ace Rig's own.
#[tauri::command]
pub fn colour_app(app: tauri::AppHandle) -> String {
    use tauri::Manager;
    let accent = app.state::<crate::AppState>().settings.lock().unwrap_or_else(|e| e.into_inner()).accent.clone();
    own_accent(&accent).map_or(String::new(), |c| Colour::rgb(c).write())
}

#[cfg(windows)]
fn with<T>(f: impl FnOnce(&Colours) -> Result<T, String>) -> Result<T, String> {
    f(&Colours { reg: &crate::reg::Windows, live: &os::Desktop, file: crate::data_dir().join("windows-colours.json") })
}

#[cfg(not(windows))]
fn with<T>(_f: impl FnOnce(&Colours) -> Result<T, String>) -> Result<T, String> {
    Err("This only works on Windows.".into())
}

fn show(c: &Colours) -> Result<WindowsColours, String> {
    Ok(WindowsColours { controls: c.board(), changed: c.changed()?, older: c.older()?, blocked: c.blocked()?, cannot: CANNOT })
}

#[tauri::command]
pub async fn colours_windows(window: tauri::WebviewWindow) -> Result<WindowsColours, String> {
    crate::only_main(&window)?;
    later(|| with(show)).await
}

#[tauri::command]
pub async fn colours_windows_set(window: tauri::WebviewWindow, id: String, value: String) -> Result<WindowsColours, String> {
    crate::only_main(&window)?;
    later(move || with(|c| c.set(&id, &value).and_then(|_| show(c)))).await
}

#[tauri::command]
pub async fn colours_windows_undo(window: tauri::WebviewWindow, id: String) -> Result<WindowsColours, String> {
    crate::only_main(&window)?;
    later(move || with(|c| c.undo(&id).and_then(|_| show(c)))).await
}

/// Changes may be made again, without the note that could not be read.
#[tauri::command]
pub async fn colours_windows_go_on(window: tauri::WebviewWindow) -> Result<WindowsColours, String> {
    crate::only_main(&window)?;
    later(move || with(|c| c.go_on().and_then(|_| show(c)))).await
}

/// Back to the colour from before Ace Rig.
#[tauri::command]
pub async fn colours_windows_undo_all(window: tauri::WebviewWindow, id: String) -> Result<WindowsColours, String> {
    crate::only_main(&window)?;
    later(move || with(|c| c.undo_all(&id).and_then(|_| show(c)))).await
}

#[cfg(windows)]
mod os {
    use super::{from_bgr, Live};
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};
    use windows_sys::Win32::Foundation::LPARAM;
    use windows_sys::Win32::Graphics::Gdi::{GetSysColor, SetSysColors};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};

    pub struct Desktop;

    fn plain(c: [u8; 3]) -> u32 {
        super::bgr(c) & 0xff_ffff
    }

    fn wallpaper<T>(f: impl FnOnce(&IDesktopWallpaper) -> windows::core::Result<T>) -> windows::core::Result<T> {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        // The object has to be gone before COM is.
        let done = unsafe { CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) }.and_then(|w| f(&w));
        if com {
            unsafe { CoUninitialize() };
        }
        done
    }

    impl Live for Desktop {
        fn desktop(&self) -> Option<[u8; 3]> {
            wallpaper(|w| unsafe { w.GetBackgroundColor() }).ok().map(|c| from_bgr(c.0))
        }
        fn set_desktop(&self, c: [u8; 3]) -> Result<(), String> {
            wallpaper(|w| unsafe { w.SetBackgroundColor(COLORREF(plain(c))) }).map_err(|e| format!("Windows did not change the colour: {}", e.message()))
        }
        fn system(&self, which: i32) -> [u8; 3] {
            from_bgr(unsafe { GetSysColor(which) })
        }
        fn set_system(&self, colours: &[(i32, [u8; 3])]) -> Result<(), String> {
            let (which, to): (Vec<i32>, Vec<u32>) = colours.iter().map(|(n, c)| (*n, plain(*c))).unzip();
            if unsafe { SetSysColors(which.len() as i32, which.as_ptr(), to.as_ptr()) } == 0 {
                return Err(format!("Windows did not change the colour: {}", std::io::Error::last_os_error()));
            }
            Ok(())
        }
        fn announce(&self) {
            let what: Vec<u16> = "ImmersiveColorSet".encode_utf16().chain(Some(0)).collect();
            unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, what.as_ptr() as LPARAM, SMTO_ABORTIFHUNG, 200, std::ptr::null_mut()) };
        }
    }
}

/// Only on stand-ins: a registry in memory and a desktop that is a few numbers.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::reg::fake::Fake;
    use std::cell::{Cell, RefCell};

    struct Pretend<'a> {
        /// What Windows does once it is told of a colour.
        then: Option<&'a dyn Fn()>,
        desktop: Cell<[u8; 3]>,
        system: RefCell<BTreeMap<i32, [u8; 3]>>,
        refuse: bool,
        told: Cell<u32>,
    }

    impl Pretend<'_> {
        fn new() -> Self {
            Pretend { then: None, desktop: Cell::new([1, 2, 3]), system: RefCell::new([(HIGHLIGHT, [0, 120, 212]), (HIGHLIGHT_TEXT, [255; 3]), (HOT, [0, 102, 204])].into()), refuse: false, told: Cell::new(0) }
        }
    }

    impl Live for Pretend<'_> {
        fn desktop(&self) -> Option<[u8; 3]> {
            Some(self.desktop.get())
        }
        fn set_desktop(&self, c: [u8; 3]) -> Result<(), String> {
            self.desktop.set(c);
            Ok(())
        }
        fn system(&self, which: i32) -> [u8; 3] {
            self.system.borrow()[&which]
        }
        fn set_system(&self, colours: &[(i32, [u8; 3])]) -> Result<(), String> {
            if self.refuse {
                return Err("refused".into());
            }
            self.system.borrow_mut().extend(colours.iter().copied());
            Ok(())
        }
        fn announce(&self) {
            self.told.set(self.told.get() + 1);
            if let Some(then) = self.then {
                then();
            }
        }
    }

    /// The registry of an Ace Rig that ends after so many writes.
    struct Dies<'a>(&'a Fake, Cell<usize>);

    impl Reg for Dies<'_> {
        fn get(&self, root: Root, key: &str, name: &str) -> Option<Data> {
            self.0.get(root, key, name)
        }
        fn values(&self, root: Root, key: &str) -> Vec<(String, Data)> {
            self.0.values(root, key)
        }
        fn set(&self, key: &str, name: &str, data: &Data) -> Result<(), String> {
            assert!(self.1.get() > 0, "the end, as meant");
            self.1.set(self.1.get() - 1);
            self.0.set(key, name, data)
        }
        fn remove(&self, key: &str, name: &str) -> Result<(), String> {
            self.0.remove(key, name)
        }
        fn remove_empty_key(&self, key: &str) -> Result<(), String> {
            self.0.remove_empty_key(key)
        }
    }

    /// A folder of its own for each test, gone at the end.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let p = std::env::temp_dir().join(format!("ace-rig-colours-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            Folder(p)
        }
        fn file(&self) -> PathBuf {
            self.0.join("memory.json")
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn registry() -> Fake {
        let r = Fake::default();
        r.put(Root::User, DWM, "AccentColor", Data::Num(0xffd4_7800));
        r.put(Root::User, DWM, "ColorizationColor", Data::Num(0xc400_78d4));
        r.put(Root::User, ACCENT, "AccentPalette", Data::Bytes((0..32).collect()));
        r.put(Root::User, AUTO.0, AUTO.1, Data::Num(1));
        r.put(Root::User, COLOURS, "Hilight", Data::Text("0 120 212".into()));
        r
    }

    #[test]
    fn every_colour_goes_on_and_comes_off_without_a_trace() {
        let folder = Folder::new("round");
        let (reg, live) = (registry(), Pretend::new());
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        let (before, system) = (reg.all(), live.system.borrow().clone());
        assert_eq!(c.read("accent"), json!("auto"));
        for (id, ..) in FIELDS {
            c.set(id, "#ff4fd8").unwrap();
            c.set(id, "#102030").unwrap();
            assert_eq!(c.read(id), json!("#102030"), "{id}");
            assert_eq!(c.changed().unwrap(), [id]);
            c.undo(id).unwrap();
            assert_eq!(reg.all(), before, "{id}");
            assert_eq!((live.desktop.get(), &*live.system.borrow()), ([1, 2, 3], &system), "{id}");
            assert!(c.changed().unwrap().is_empty());
        }
        assert!(live.told.get() >= 12);
    }

    #[test]
    fn the_accent_as_windows_keeps_it() {
        let folder = Folder::new("accent");
        let (reg, live) = (registry(), Pretend::new());
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        c.set("accent", "#0078d4").unwrap();
        assert_eq!(reg.num(Root::User, AUTO.0, AUTO.1), Some(0), "or Windows would choose again");
        assert_eq!(reg.num(Root::User, DWM, "AccentColor"), Some(0xffd4_7800));
        assert_eq!(reg.num(Root::User, DWM, "ColorizationColor"), Some(0xc400_78d4));
        let Some(Data::Bytes(p)) = reg.get(Root::User, ACCENT, "AccentPalette") else { panic!() };
        assert_eq!((p.len(), &p[12..15], &p[28..]), (32, &[0, 0x78, 0xd4][..], &[28, 29, 30, 31][..]));
        let light: Vec<u32> = p.chunks(4).take(7).map(|s| s[0] as u32 + s[1] as u32 + s[2] as u32).collect();
        assert!(light.windows(2).all(|w| w[0] > w[1]), "from light to dark: {light:?}");
        // From the wallpaper again, and back: still to what was there first.
        c.set("accent", "auto").unwrap();
        assert_eq!(c.read("accent"), json!("auto"));
        c.set("accent", "#112233").unwrap();
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), registry().all());
    }

    #[test]
    fn someone_elses_later_change_is_left_alone() {
        let folder = Folder::new("others");
        let (reg, live) = (registry(), Pretend::new());
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        c.set("desktop", "#ffffff").unwrap();
        live.desktop.set([9, 9, 9]);
        assert!(c.changed().unwrap().is_empty());
        c.undo("desktop").unwrap();
        assert_eq!(live.desktop.get(), [9, 9, 9]);
        c.set("desktop", "#ffffff").unwrap();
        live.desktop.set([8, 8, 8]);
        c.set("desktop", "#000000").unwrap();
        c.set("desktop", "#010101").unwrap();
        assert_eq!(c.older().unwrap(), BTreeMap::from([("desktop".to_string(), json!("#010203"))]));
        c.undo("desktop").unwrap();
        assert_eq!(live.desktop.get(), [8, 8, 8], "what they chose last");
        assert!(c.changed().unwrap().is_empty() && c.older().unwrap().contains_key("desktop"));
        c.undo_all("desktop").unwrap();
        assert_eq!(live.desktop.get(), [1, 2, 3], "what was there first is never forgotten");
        assert!(c.older().unwrap().is_empty() && c.memory().unwrap().is_empty());
        // An accent chosen in Windows Settings: all of it stays, and so does the note.
        c.set("accent", "#ff4fd8").unwrap();
        assert!(c.older().unwrap().is_empty(), "undo does the same");
        reg.put(Root::User, DWM, "AccentColor", Data::Num(7));
        let theirs = reg.all();
        assert!(c.changed().unwrap().is_empty());
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), theirs);
        assert_eq!(c.older().unwrap(), BTreeMap::from([("accent".to_string(), json!("auto"))]));
        c.set("accent", "#102030").unwrap();
        c.set("accent", "#405060").unwrap();
        assert_eq!(c.changed().unwrap(), ["accent"]);
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), theirs, "what they had just before");
        // Again, over another choice: the first stays the first.
        c.set("accent", "#102030").unwrap();
        reg.put(Root::User, DWM, "AccentColor", Data::Num(8));
        c.set("accent", "#405060").unwrap();
        c.undo("accent").unwrap();
        assert_eq!(reg.num(Root::User, DWM, "AccentColor"), Some(8));
        c.undo_all("accent").unwrap();
        assert_eq!(reg.all(), registry().all());
        assert!(c.older().unwrap().is_empty() && c.changed().unwrap().is_empty());
    }

    #[test]
    fn nothing_is_lost_when_windows_writes_the_accent_itself() {
        let folder = Folder::new("itself");
        let (reg, live) = (registry(), Pretend::new());
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        c.set("accent", "#ff4fd8").unwrap();
        reg.put(Root::User, DWM, "AccentColor", Data::Num(0xffd8_4ffe));
        assert!(c.changed().unwrap().is_empty());
        assert_eq!(c.older().unwrap(), BTreeMap::from([("accent".to_string(), json!("auto"))]), "at once");
        let rewritten = reg.all();
        c.set("accent", "#102030").unwrap();
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), rewritten);
        c.set("accent", "#102030").unwrap();
        c.undo_all("accent").unwrap();
        assert_eq!(reg.all(), registry().all());
    }

    #[test]
    fn a_note_from_before_there_was_a_second_choice_is_read() {
        let old: Change = serde_json::from_value(json!({ "was": [{ "Desktop": [1, 2, 3] }], "ours": [{ "Desktop": [4, 5, 6] }] })).unwrap();
        assert_eq!((old.before_us(), old.also.len()), (&[Place::Desktop([1, 2, 3])][..], 0));
    }

    #[test]
    fn an_end_halfway_over_their_choice_loses_neither() {
        for writes in 0..7 {
            let folder = Folder::new("theirs");
            let (reg, live) = (registry(), Pretend::new());
            let c = Colours { reg: &reg, live: &live, file: folder.file() };
            c.set("accent", "#102030").unwrap();
            reg.put(Root::User, DWM, "AccentColor", Data::Num(9));
            let theirs = reg.all();
            let dies = Dies(&reg, Cell::new(writes));
            let dying = Colours { reg: &dies, live: &live, file: folder.file() };
            assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dying.set("accent", "#ff4fd8"))).is_err());
            c.undo("accent").unwrap();
            assert_eq!(reg.all(), theirs, "{writes} written");
            c.undo_all("accent").unwrap();
            assert_eq!(reg.all(), registry().all(), "{writes} written");
        }
    }

    #[test]
    fn windows_may_write_a_place_again_in_its_own_way() {
        let folder = Folder::new("rewrites");
        let reg = registry();
        let own_way = || reg.put(Root::User, DWM, "ColorizationColor", Data::Num(0xc4ff_ffff));
        // While it is told: that is known to come from here, so all of it goes back.
        let live = Pretend { then: Some(&own_way), ..Pretend::new() };
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        c.set("accent", "#ff4fd8").unwrap();
        assert_eq!(reg.num(Root::User, DWM, "ColorizationColor"), Some(0xc4ff_ffff));
        let quiet = Pretend::new();
        let c = Colours { reg: &reg, live: &quiet, file: folder.file() };
        assert_eq!(c.changed().unwrap(), ["accent"]);
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), registry().all());
        // Later: nobody chose another colour, so that goes back with the rest.
        c.set("accent", "#ff4fd8").unwrap();
        own_way();
        reg.put(Root::User, ACCENT, "AccentPalette", Data::Bytes(vec![7; 32]));
        assert_eq!(c.changed().unwrap(), ["accent"]);
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), registry().all());
        assert!(c.changed().unwrap().is_empty() && c.memory().unwrap().is_empty());
    }

    #[test]
    fn without_the_old_note_nothing_changes_until_the_user_says_so() {
        let folder = Folder::new("lost");
        let (reg, live) = (registry(), Pretend::new());
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        assert_eq!(c.blocked().unwrap(), None);
        std::fs::write(folder.file(), b"{\"accent\": {\"was\": [").unwrap();
        // The first try finds it, and the next ones still know.
        for _ in 0..2 {
            assert_eq!(c.set("accent", "#ff4fd8"), Err(LOST.into()));
            assert_eq!(show(&c).unwrap().blocked, Some(LOST));
        }
        assert_eq!(reg.all(), registry().all());
        // Notes about other files do not count.
        std::fs::write(folder.0.join("other.unreadable-1.json"), b"x").unwrap();
        c.go_on().unwrap();
        assert_eq!(c.blocked().unwrap(), None);
        let names: Vec<String> = std::fs::read_dir(&folder.0).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        assert!(names.iter().any(|n| n.starts_with("memory.given-up-")), "kept: {names:?}");
        c.set("accent", "#ff4fd8").unwrap();
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), registry().all());
    }

    #[test]
    fn from_the_wallpaper_and_back_to_the_old_shades() {
        let folder = Folder::new("wallpaper");
        let (reg, live) = (registry(), Pretend::new());
        reg.put(Root::User, AUTO.0, AUTO.1, Data::Num(0));
        let before = reg.all();
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        c.set("accent", "auto").unwrap();
        // Windows chooses, a while later, and again with the next wallpaper.
        for n in [5, 6] {
            reg.put(Root::User, DWM, "AccentColor", Data::Num(n));
            reg.put(Root::User, ACCENT, "AccentPalette", Data::Bytes(vec![n as u8; 32]));
            reg.put(Root::User, ACCENT, "StartColorMenu", Data::Num(n));
            assert_eq!(c.changed().unwrap(), ["accent"]);
        }
        c.undo("accent").unwrap();
        assert_eq!(reg.all(), before);
        assert!(c.changed().unwrap().is_empty());
    }

    #[test]
    fn an_end_halfway_through_can_be_undone() {
        for first in [None, Some("#102030"), Some("auto")] {
            for writes in 0..7 {
                let folder = Folder::new("halfway");
                let (reg, live) = (registry(), Pretend::new());
                let c = Colours { reg: &reg, live: &live, file: folder.file() };
                if let Some(v) = first {
                    c.set("accent", v).unwrap();
                }
                if first == Some("auto") {
                    reg.put(Root::User, DWM, "AccentColor", Data::Num(5));
                }
                let dies = Dies(&reg, Cell::new(writes));
                let dying = Colours { reg: &dies, live: &live, file: folder.file() };
                assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dying.set("accent", "#ff4fd8"))).is_err());
                let anything = reg.all() != registry().all();
                assert_eq!(!c.changed().unwrap().is_empty(), anything, "{first:?}, {writes} written");
                c.undo("accent").unwrap();
                assert_eq!(reg.all(), registry().all(), "{first:?}, {writes} written");
                assert!(c.changed().unwrap().is_empty());
            }
        }
    }

    #[test]
    fn a_change_that_fails_leaves_nothing_behind() {
        let folder = Folder::new("fails");
        let (reg, live) = (registry(), Pretend { refuse: true, ..Pretend::new() });
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        assert!(c.set("selection", "#ff4fd8").is_err());
        assert_eq!(reg.all(), registry().all());
        assert!(c.changed().unwrap().is_empty());
        let reg = Fake { refuse: Some("ColorizationColor"), ..registry() };
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        assert!(c.set("accent", "#ff4fd8").is_err());
        assert_eq!(c.read("accent"), json!("auto"));
        assert_eq!(reg.num(Root::User, DWM, "AccentColor"), Some(0xffd4_7800));
        // Kept in a way we do not know: not touched at all.
        let reg = registry();
        reg.put(Root::User, ACCENT, "AccentPalette", Data::Num(1));
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        assert_eq!(c.set("accent", "#ff4fd8"), Err(ODD.into()));
    }

    #[test]
    fn only_solid_colours_and_known_names() {
        let folder = Folder::new("bad");
        let (reg, live) = (registry(), Pretend::new());
        let c = Colours { reg: &reg, live: &live, file: folder.file() };
        for (id, v) in [("accent", "#ff4fd880"), ("accent", "red"), ("desktop", "auto"), ("taskbar", "#ffffff"), ("", "")] {
            assert!(c.set(id, v).is_err(), "{id} {v}");
        }
        assert_eq!(reg.all(), registry().all());
        assert!(!folder.file().exists());
    }

    #[test]
    fn selected_text_can_be_read_on_any_colour() {
        for c in [[255, 255, 255], [0, 0, 0], [255, 79, 216], [0, 120, 212], [119, 119, 119], [255, 255, 0]] {
            assert!(contrast(ink_on(c), c) >= 4.5, "{c:?}");
        }
    }

    #[test]
    fn saved_and_recent() {
        let mut k = Kept::default();
        k.save(&[json!("#112233"), json!("#112233"), json!("#11223344")]).unwrap();
        assert_eq!(k.saved.len(), 2);
        assert!(k.save(&[json!("pink")]).is_err());
        assert!(k.save(&vec![json!("#112233"); MOST_SAVED + 1]).is_err());
        assert_eq!(k.saved.len(), 2, "as it was");
        for n in 0..20 {
            k.used(&json!(format!("#0000{n:02x}"))).unwrap();
        }
        k.used(&json!("#00000f")).unwrap();
        assert_eq!((k.recent.len(), k.recent[0].write(), k.recent[1].write()), (MOST_RECENT, json!("#00000f"), json!("#000013")));
        let read: Kept = serde_json::from_value(json!({ "saved": ["#112233", 7, "x"], "recent": "no" })).unwrap();
        assert_eq!((read.saved.len(), read.recent.len()), (1, 0));
    }

    #[test]
    fn ace_rigs_own_accent() {
        assert_eq!([tidy(""), tidy("windows"), tidy("#ABCDEF"), tidy("#abcdef80"), tidy("url(x)")], ["", "windows", "#abcdef", "", ""]);
        assert_eq!((own_accent(""), own_accent("#0a0b0c")), (None, Some([10, 11, 12])));
    }
}