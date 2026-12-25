//! How windows look: the outlines, and what Windows lets another program change about a
//! window's frame. Part of the window tools' thread, which owns the border it draws with.
//!
//! What is changed on a window is written down before it is changed. The list is used when the
//! look is turned off, by the guard when Ace Rig ends without doing that, and by the next Ace
//! Rig if there was no guard either. The outlines are windows of Ace Rig's own, so they go with it.

use super::buttons::Covers;
use super::*;
use crate::style::{Dress, Edge, Paint};
use std::collections::HashSet;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};

// The numbers Windows has for the parts of a frame.
const DARK: u32 = 20;
const CORNERS: u32 = 33;
const LINE: u32 = 34;
const TITLE: u32 = 35;
const TEXT: u32 = 36;
const BACKDROP: u32 = 38;
/// "The usual colour" and "no line at all".
const USUAL: u32 = 0xffff_ffff;
const NO_LINE: u32 = 0xffff_fffe;
/// How often a program may take a setting back before it is let have its way.
const PATIENCE: u32 = 5;

/// The number of this Windows' build.
pub fn build() -> u32 {
    use crate::reg::{Reg, Root, Windows};
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| Windows.get(Root::Machine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|d| d.text()?.parse().ok()).unwrap_or(0))
}

/// None for the colours, which Windows takes but does not tell.
fn get(w: Win, what: u32) -> Option<u32> {
    let mut v = 0u32;
    (unsafe { DwmGetWindowAttribute(w as HWND, what, (&mut v as *mut u32).cast(), 4) } == 0).then_some(v)
}

/// Goes to Windows, not to the program, so a program that is stuck does not hold it up.
fn set(w: Win, what: u32, v: u32) {
    #[cfg(test)]
    super::live::only_in_private();
    unsafe { DwmSetWindowAttribute(w as HWND, what, (&v as *const u32).cast(), 4) };
}

fn usual(what: u32) -> u32 {
    if [LINE, TITLE, TEXT].contains(&what) { USUAL } else { 0 }
}

/// How round a window's corners are, in pixels at 100% scaling.
pub fn radius(w: Win) -> f32 {
    if build() < 22000 {
        return 0.0;
    }
    match get(w, CORNERS) {
        Some(1) => 0.0,
        Some(3) => 4.0,
        _ => 8.0,
    }
}

/// The title bar shows Mica or acrylic, unless a colour covers it.
pub fn glass(w: Win) -> bool {
    matches!(get(w, BACKDROP), Some(2..=4))
}

fn cloaked(w: Win) -> bool {
    get(w, DWMWA_CLOAKED as u32).is_some_and(|c| c != 0)
}

// ---------- what was changed ----------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Change {
    what: u32,
    before: u32,
    /// Everything it was set to since, the latest last. Anything else found there is the
    /// program's own doing.
    ours: Vec<u32>,
}

impl Change {
    fn put_back(&self, w: Win) {
        if get(w, self.what).is_none_or(|now| self.ours.contains(&now)) {
            set(w, self.what, self.before);
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Worn {
    window: Win,
    owner: (u32, u32),
    changes: Vec<Change>,
}

impl Worn {
    fn put_back(&self) {
        // The number of a closed window may belong to another by now.
        if owner(self.window) == self.owner {
            self.changes.iter().for_each(|c| c.put_back(self.window));
        }
    }
}

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
struct List {
    /// The Ace Rig that wrote it.
    by: u32,
    windows: Vec<Worn>,
}

fn list_file() -> PathBuf {
    if cfg!(test) {
        std::env::temp_dir().join(format!("acerig-style-windows-{}.json", std::process::id()))
    } else {
        crate::data_dir().join("style-windows.json")
    }
}

const LOST: &str = "Ace Rig could not read its list of what it changed on windows last time (style-windows.json). Windows that were open then may still have some of the old look. Close and open those programs to put them right.";

/// Puts back what an Ace Rig left behind: that of process `by`, or any. Answers with what to
/// tell the user when the list makes no sense.
fn recover(file: &Path, by: Option<u32>) -> Option<&'static str> {
    let makes_sense = match std::fs::read(file) {
        Ok(b) => serde_json::from_slice::<List>(&b).is_ok(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if !makes_sense && by.is_some() {
        // The guard has nobody to tell, so it is left for the next Ace Rig to find.
        return Some(LOST);
    }
    // One that makes no sense is moved aside here.
    if let Ok(list) = read_saved::<List>(file) {
        if makes_sense && by.is_none_or(|p| p == list.by) {
            list.windows.iter().for_each(Worn::put_back);
            let _ = std::fs::remove_file(file);
        }
    }
    (!makes_sense).then_some(LOST)
}

// ---------- the guard ----------

const GUARD: &str = "--style-guard";
static GUARDING: Mutex<Option<std::process::Child>> = Mutex::new(None);

/// Starts a second, windowless Ace Rig that waits for this one to end, however it ends, and
/// then puts windows back. It is the program the taskbar's guard uses.
fn start_guard() -> Result<(), String> {
    let mut held = GUARDING.lock().unwrap_or_else(|e| e.into_inner());
    if held.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
        return Ok(());
    }
    let child = crate::taskbar::guard_program().and_then(|p| std::process::Command::new(p).arg(GUARD).arg(std::process::id().to_string()).spawn());
    *held = Some(child.map_err(|e| format!("The guard that puts windows back after a crash did not start: {e}"))?);
    Ok(())
}

/// Nothing is left to put back.
fn stop_guard() {
    if let Some(mut c) = GUARDING.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn guard(pid: u32, file: &Path) {
    unsafe {
        let p = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !p.is_null() {
            WaitForSingleObject(p, INFINITE);
            CloseHandle(p);
        }
    }
    recover(file, Some(pid));
}

/// Runs as that guard when started as one. True means the work is done and the caller must
/// not start the app.
pub fn ran_as_guard() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(GUARD) {
        return false;
    }
    if let Some(pid) = args.next().and_then(|a| a.parse().ok()) {
        guard(pid, &list_file());
    }
    true
}

// ---------- the look ----------

/// What an outline is drawn with. The width, glow and radius are in pixels at 100% scaling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub from: [u8; 3],
    pub to: [u8; 3],
    pub width: u32,
    pub glow: u32,
    pub radius: f32,
}

struct Known {
    owner: (u32, u32),
    /// Not a program of the administrator's or one Windows protects.
    ours_to_change: bool,
    exe: String,
}

pub struct Styler {
    want: Dress,
    known: HashMap<Win, Known>,
    worn: HashMap<Win, Worn>,
    /// Settings that programs keep taking back, with how often.
    taken_back: HashMap<(Win, u32), u32>,
    /// Outlines of the windows that are not in front.
    lines: HashMap<Win, Border>,
    /// Ace Rig's buttons over those of windows.
    pub covers: Covers,
    front: Win,
    file: PathBuf,
    /// Has to be there before anything is changed that would outlive Ace Rig.
    guard: fn() -> Result<(), String>,
    trouble: Option<String>,
    /// What an earlier Ace Rig changed is not known. Said until this one ends.
    lost: Option<&'static str>,
}

fn colour_number(p: Paint, accent: [u8; 3]) -> Option<u32> {
    let number = |c: [u8; 3]| c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16;
    match p {
        Paint::Windows => None,
        Paint::Nothing => Some(NO_LINE),
        Paint::Accent => Some(number(accent)),
        Paint::Rgb(c) => Some(number(c)),
    }
}

impl Styler {
    pub fn new() -> Styler {
        let file = list_file();
        let lost = recover(&file, None);
        Styler { lost, want: Dress::default(), known: HashMap::new(), worn: HashMap::new(), taken_back: HashMap::new(), lines: HashMap::new(), covers: Covers::new(), front: 0, file, guard: if cfg!(test) { || Ok(()) } else { start_guard }, trouble: None }
    }

    /// Whether there is anything to keep up with.
    pub fn busy(&self) -> bool {
        self.want.active.on || self.want.others.on || self.want.buttons.is_some() || self.frames()
    }

    /// Whether the look changes the frames of windows, and not only draws around them.
    fn frames(&self) -> bool {
        let w = &self.want;
        w.corners.is_some() || w.dark.is_some() || w.backdrop.is_some() || [w.title, w.text, w.active.line, w.others.line].iter().any(|p| *p != Paint::Windows)
    }

    pub fn active_on(&self) -> bool {
        self.want.active.on
    }

    /// The lowest part of the outline a window that is not in front has, if it can be seen.
    pub fn under(&self, w: Win) -> Option<Win> {
        self.lines.get(&w).map(|b| b.strips[3].0).filter(|s| unsafe { IsWindowVisible(*s as HWND) } != 0)
    }

    /// The windows whose moves matter.
    pub fn outlined(&self) -> impl Iterator<Item = Win> + '_ {
        self.lines.keys().copied().chain(self.covers.windows())
    }

    /// Changes over to another look. The next `sync` does the rest.
    pub fn dress(&mut self, want: Dress) {
        self.want = want;
        self.taken_back.clear();
        self.trouble = None;
        if self.want.buttons.is_none() {
            self.covers.clear();
        }
        self.covers.look_again();
        if !self.busy() {
            self.undress();
        }
    }

    pub fn trouble(&self) -> Option<String> {
        let all: Vec<&str> = self.lost.into_iter().chain(self.trouble.as_deref()).collect();
        (!all.is_empty()).then(|| all.join(" "))
    }

    /// Takes everything off, everywhere.
    pub fn undress(&mut self) {
        self.lines.clear();
        self.covers.clear();
        self.known.clear();
        self.worn.drain().for_each(|(_, w)| w.put_back());
        self.nothing_worn();
    }

    fn nothing_worn(&self) {
        if self.worn.is_empty() {
            let _ = std::fs::remove_file(&self.file);
            stop_guard();
        }
    }

    /// Whether the look is for this window: one with a title bar or an edge to size it by, of
    /// a program that may be changed and is not to be left alone.
    fn suits(&mut self, w: Win) -> bool {
        let (st, ex) = style(w);
        if st & WS_VISIBLE == 0 || ex & WS_EX_TOOLWINDOW != 0 || (st & WS_CAPTION != WS_CAPTION && st & WS_THICKFRAME == 0) || !is_app(w) {
            return false;
        }
        let who = owner(w);
        if self.known.get(&w).is_none_or(|k| k.owner != who) {
            let ours = who.0 == unsafe { GetCurrentProcessId() };
            let ours_to_change = ours || integrity(Some(who.0)).is_some_and(|theirs| integrity(None).is_some_and(|ours| theirs <= ours));
            let exe = sound::app(w).unwrap_or_default();
            self.known.insert(w, Known { owner: who, ours_to_change, exe: exe.rsplit('\\').next().unwrap_or_default().into() });
        }
        let k = &self.known[&w];
        k.ours_to_change && !k.exe.is_empty() && !self.want.skip.contains(&k.exe) && !is_game(w)
    }

    fn line_of(&self, w: Win, e: Edge, accent: [u8; 3]) -> Option<Line> {
        let rgb = |p: Paint| match p {
            Paint::Accent => Some(accent),
            Paint::Rgb(c) => Some(c),
            _ => None,
        };
        let from = rgb(e.colour).filter(|_| e.on)?;
        Some(Line { from, to: rgb(e.fade_to).unwrap_or(from), width: e.thickness, glow: e.glow, radius: if e.follow { radius(w) } else { 0.0 } })
    }

    /// The outline of the window in front, if the look has one for it.
    pub fn active_line(&mut self, w: Win, accent: [u8; 3]) -> Option<Line> {
        if !self.want.active.on || !self.suits(w) {
            return None;
        }
        self.line_of(w, self.want.active, accent)
    }

    fn wants(&self, active: bool, accent: [u8; 3]) -> Vec<(u32, u32)> {
        let w = &self.want;
        let edge = if active { &w.active } else { &w.others };
        let all = [(DARK, w.dark.map(u32::from)), (CORNERS, w.corners), (LINE, colour_number(edge.line, accent)), (TITLE, colour_number(w.title, accent)), (TEXT, colour_number(w.text, accent)), (BACKDROP, w.backdrop)];
        all.into_iter().filter_map(|(what, v)| Some((what, v?))).collect()
    }

    /// Brings every window up to date, or with `all` false only the outlines of `moved` ones.
    pub fn sync(&mut self, front: Win, quiet: bool, all: bool, moved: &[Win], accent: [u8; 3]) {
        if !self.busy() {
            return;
        }
        if !all && front == self.front {
            if let Some(look) = self.want.buttons.filter(|_| !quiet) {
                moved.iter().for_each(|w| self.covers.follow(&look, *w, accent));
            }
            for w in moved.iter().filter(|w| self.lines.contains_key(w)).copied().collect::<Vec<_>>() {
                let ok = !quiet && self.suits(w);
                self.outline(w, ok, accent);
            }
            return;
        }
        self.front = front;
        let every = windows();
        let here: HashSet<Win> = every.iter().copied().collect();
        self.known.retain(|w, _| here.contains(w));
        self.taken_back.retain(|(w, _), _| here.contains(w));
        let suited: Vec<Win> = every.into_iter().filter(|w| self.suits(*w)).collect();
        if self.trouble.is_none() && (self.frames() || !self.worn.is_empty()) {
            self.frame_all(&suited, front, accent);
        }
        if let Some(look) = self.want.buttons {
            // Nothing while a game or a presentation has the screen. After the frames, since the
            // buttons go by the title bar's colour.
            let covered: Vec<(Win, String)> = suited.iter().filter(|_| !quiet).map(|w| (*w, self.known.get(w).map(|k| k.exe.clone()).unwrap_or_default())).collect();
            self.covers.sync(&look, &covered, front, self.want.title != Paint::Windows, accent);
        }
        self.lines.retain(|w, _| *w != front && suited.contains(w) && !minimised(*w));
        if self.want.others.on {
            for w in suited.into_iter().filter(|w| *w != front) {
                self.outline(w, !quiet, accent);
            }
        } else {
            self.lines.clear();
        }
    }

    /// Nothing about any window itself was changed.
    #[cfg(test)]
    pub fn touched_nothing(&self) -> bool {
        self.worn.is_empty() && !self.file.exists()
    }

    pub fn beat(&mut self, accent: [u8; 3]) {
        if let Some(look) = self.want.buttons {
            self.covers.beat(&look, accent);
        }
    }

    fn outline(&mut self, w: Win, ok: bool, accent: [u8; 3]) {
        let line = self.line_of(w, self.want.others, accent);
        match (frame(w).filter(|_| ok && shown(w) && !maximised(w)), line) {
            (Some(f), Some(line)) => {
                if let std::collections::hash_map::Entry::Vacant(e) = self.lines.entry(w) {
                    let Ok(b) = Border::new() else { return };
                    e.insert(b);
                }
                if let Some(b) = self.lines.get_mut(&w) {
                    b.show(w, f, line);
                }
            }
            _ => {
                if let Some(b) = self.lines.get(&w) {
                    b.hide();
                }
            }
        }
    }

    fn frame_all(&mut self, suited: &[Win], front: Win, accent: [u8; 3]) {
        // Windows that closed, and those that are now a game's or to be left alone. One that is
        // only hidden keeps its look for when it is back.
        self.worn.retain(|w, worn| {
            let stays = suited.contains(w) || (owner(*w) == worn.owner && unsafe { IsWindowVisible(*w as HWND) } == 0);
            if !stays {
                worn.put_back();
            }
            stays
        });
        let (mut to_do, mut new) = (Vec::new(), false);
        for &w in suited {
            // One on another desktop has its turn when it is shown.
            if cloaked(w) {
                continue;
            }
            let wants = self.wants(w == front, accent);
            let worn = self.worn.entry(w).or_insert_with(|| Worn { window: w, owner: owner(w), changes: Vec::new() });
            worn.changes.retain(|c| {
                let stays = wants.iter().any(|(what, _)| *what == c.what);
                if !stays {
                    c.put_back(w);
                }
                stays
            });
            for (what, v) in wants {
                let now = get(w, what);
                let i = match worn.changes.iter().position(|c| c.what == what) {
                    Some(i) => i,
                    None => {
                        if self.taken_back.get(&(w, what)).is_some_and(|n| *n >= PATIENCE) {
                            continue;
                        }
                        worn.changes.push(Change { what, before: now.unwrap_or(usual(what)), ours: Vec::new() });
                        worn.changes.len() - 1
                    }
                };
                let c = &mut worn.changes[i];
                if let Some(own) = now.filter(|n| !c.ours.is_empty() && !c.ours.contains(n)) {
                    // The program changed it since, so that is what it goes back to.
                    c.before = own;
                    new = true;
                    let times = self.taken_back.entry((w, what)).or_default();
                    *times += 1;
                    if *times >= PATIENCE {
                        worn.changes.remove(i);
                        continue;
                    }
                }
                if c.ours.last() != Some(&v) || now.is_some_and(|n| n != v) {
                    new |= !c.ours.contains(&v);
                    c.ours.retain(|o| *o != v);
                    c.ours.push(v);
                    to_do.push((w, what, v));
                }
            }
        }
        self.worn.retain(|_, w| !w.changes.is_empty());
        if self.worn.is_empty() {
            return self.nothing_worn();
        }
        if new {
            let list = List { by: std::process::id(), windows: self.worn.values().cloned().collect() };
            if let Err(e) = (self.guard)().and_then(|_| write_saved(&self.file, &list)) {
                // Not to be put back for certain means not to be changed.
                note(&format!("style: {e}"));
                self.worn.drain().for_each(|(_, w)| w.put_back());
                self.trouble = Some(format!("Only the outlines are shown. {e}"));
                return self.nothing_worn();
            }
        }
        to_do.into_iter().for_each(|(w, what, v)| set(w, what, v));
    }
}

/// The programs with a window that a look could be for, as "name.exe".
pub fn programs() -> Vec<String> {
    let ours = unsafe { GetCurrentProcessId() };
    let suits = |w: &Win| is_app(*w) && shown(*w) && style(*w).1 & WS_EX_TOOLWINDOW == 0 && style(*w).0 & WS_CAPTION == WS_CAPTION && owner(*w).0 != ours;
    let names = windows().into_iter().filter(suits).filter_map(sound::app).filter_map(|p| p.rsplit('\\').next().map(String::from));
    names.collect::<BTreeSet<_>>().into_iter().collect()
}

#[cfg(test)]
#[path = "windows_tools_style_live.rs"]
pub mod live;