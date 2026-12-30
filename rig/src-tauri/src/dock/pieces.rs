//! What each piece puts on the dock. A new kind of piece needs three things: what it wants to know
//! in `Facts` (filled on the worker thread, in `host`), an arm in `put`, and what a press on it
//! does, an arm of `Target` in `host`. The layout, the drawing and the hiding know nothing of it.

use super::apps::App;
use super::model::{local_path, Piece};
use super::pc::{need, Chord, Do, Known};
use super::scene::{Back, Cell, Face, Marks, Start};
use super::towns::Town;
use super::weather::{self, Report};
use crate::dock_tray::{Battery, Network, SystemPanel, Volume};

/// What the pieces are made from, as the worker thread last found it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub apps: Vec<App>,
    pub tray: Vec<Tray>,
    /// The time, and the date.
    pub clock: Vec<String>,
    /// What the other pieces show.
    pub known: Known,
}

/// A tray icon, as far as the dock shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tray {
    pub id: String,
    pub name: String,
    /// Behind the arrow on Windows' own taskbar.
    pub hidden: bool,
}

/// What a cell stands for: who gets the presses on it.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    App(String),
    Tray(String),
    /// Windows' own list of hidden icons.
    HiddenTray,
    Clock,
    Start,
    Control(Control),
    Stats,
    /// Back, play or pause, next.
    Media(i32),
    Desktop(usize),
    Chord(Chord),
    Bin,
    Folder { path: String, newest: bool },
    Weather,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Volume,
    Network,
    Battery,
    Brightness,
    Power,
    Mode,
    Wsl,
}

/// Each by its option, and whether it is there without being asked for.
const CONTROLS: [(&str, Control, bool); 7] = [
    ("volume", Control::Volume, true),
    ("network", Control::Network, true),
    ("battery", Control::Battery, true),
    ("brightness", Control::Brightness, true),
    ("power", Control::Power, true),
    ("mode", Control::Mode, false),
    ("wsl", Control::Wsl, false),
];

/// Signs in Windows' own symbol fonts, which Windows 10 and 11 both have.
mod sign {
    pub const SEARCH: char = '\u{e721}';
    pub const OVERVIEW: char = '\u{e7c4}';
    pub const DESKTOP: char = '\u{e7f4}';
    pub const BRIGHT: char = '\u{e706}';
    pub const GAME: char = '\u{e7fc}';
    pub const LINUX: char = '\u{e756}';
    pub const BACK: char = '\u{e892}';
    pub const PLAY: char = '\u{e768}';
    pub const PAUSE: char = '\u{e769}';
    pub const NEXT: char = '\u{e893}';
    pub const MUSIC: char = '\u{ec4f}';
}

const BINS: [&str; 2] = ["bin:empty", "bin:full"];

/// Whether a bin piece shows Windows' own picture and not the one that is drawn here.
pub fn plain_bin(p: &Piece) -> bool {
    p.kind == "bin" && p.word("back", &BIN_BACKS) == "plain"
}

/// Windows draws its bin as it is at that moment, so there is a picture for each.
pub fn bin_picture(full: bool) -> &'static str {
    BINS[full as usize]
}

pub fn folder_picture(path: &str) -> String {
    format!("folder:{path}")
}

/// The folder of a stack, if it is one that may be shown.
pub fn folder_of(p: &Piece) -> Option<&str> {
    p.options.get("path").and_then(|v| v.as_str()).filter(|t| p.kind == "folder" && local_path(t))
}

/// What a piece wants to know, as `pc::need` has it. 0 for what the worker finds anyway.
pub fn needs(p: &Piece) -> u32 {
    match p.kind.as_str() {
        "controls" => CONTROLS.iter().filter(|c| p.flag(c.0, c.2)).fold(0, |all, c| {
            all | match c.1 {
                Control::Volume | Control::Network | Control::Battery => need::SYSTEM,
                Control::Brightness => 0,
                Control::Power => need::POWER,
                Control::Mode => need::MODE,
                Control::Wsl => need::WSL,
            }
        }),
        "stats" => need::STATS,
        "media" => need::MEDIA,
        "desktops" => need::DESKTOPS,
        "bin" => need::BIN,
        "weather" if Town::of(p).is_some() => need::WEATHER,
        _ => 0,
    }
}

fn volume_sign(v: Volume) -> char {
    match v.percent {
        _ if v.muted => '\u{e74f}',
        0 => '\u{e992}',
        1..=33 => '\u{e993}',
        34..=66 => '\u{e994}',
        _ => '\u{e995}',
    }
}

fn battery_sign(b: Battery) -> char {
    let step = (b.percent.min(100) as u32 + 5) / 10;
    let at = match (b.charging, step) {
        (false, 10) => 0xe83f,
        (false, n) => 0xe850 + n,
        (true, 10) => 0xea93,
        (true, 9) => 0xe83e,
        (true, n) => 0xe85a + n,
    };
    char::from_u32(at).unwrap_or('\u{e83f}')
}

fn power_name(id: &str) -> &str {
    match id {
        "efficiency" => "Best power efficiency",
        "balanced" => "Balanced",
        "performance" => "Best performance",
        other => other,
    }
}

const POWERS: [&str; 3] = ["efficiency", "balanced", "performance"];

/// The sign of a control, whether it is pale, the number beside it, and its name. None for what
/// this PC does not have.
fn control(c: Control, k: &Known) -> Option<(char, bool, Option<u8>, String)> {
    Some(match c {
        Control::Volume => {
            let v = k.volume?;
            let name = if v.muted { "Volume, muted".into() } else { format!("Volume {}%", v.percent) };
            (volume_sign(v), false, (!v.muted).then_some(v.percent), name)
        }
        Control::Network => match k.network? {
            Network::Internet => ('\u{e774}', false, None, "Connected to the internet".into()),
            Network::Local => ('\u{e774}', true, None, "Connected, without internet".into()),
            Network::SignIn => ('\u{e7ba}', false, None, "This network wants you to sign in".into()),
            Network::None => ('\u{f384}', true, None, "Not connected".into()),
        },
        Control::Battery => {
            let b = k.battery?;
            let how = if b.charging { ", charging" } else if b.plugged_in { ", plugged in" } else { "" };
            (battery_sign(b), false, Some(b.percent), format!("Battery {}%{how}", b.percent))
        }
        Control::Brightness => (sign::BRIGHT, false, None, "Screen brightness".into()),
        Control::Power => {
            let p = k.power.as_deref()?;
            let sign = match p {
                "efficiency" => '\u{ec48}',
                "performance" => '\u{ec4a}',
                _ => '\u{ec49}',
            };
            (sign, false, None, format!("Power mode: {}", power_name(p)))
        }
        Control::Mode => {
            let on = k.modes.iter().find(|m| m.0 == k.mode);
            (sign::GAME, on.is_none(), None, on.map_or("No gaming mode is on".into(), |m| format!("{} mode is on", m.1)))
        }
        Control::Wsl => {
            let runs = k.wsl?;
            (sign::LINUX, !runs, None, if runs { "WSL is running" } else { "WSL is stopped" }.into())
        }
    })
}

/// A percentage that keeps its width, so that nothing beside it moves.
fn percent(n: u32) -> String {
    let t = n.min(999).to_string();
    format!("{}{t}%", "\u{2007}".repeat(3 - t.len()))
}

/// Bytes a second in four places at most.
fn speed(n: u64) -> String {
    const KB: f64 = 1024.0;
    let n = n as f64;
    if n >= KB * KB * 10.0 {
        format!("{:.0} MB/s", n / KB / KB)
    } else if n >= KB * KB {
        format!("{:.1} MB/s", n / KB / KB)
    } else {
        format!("{:.0} KB/s", n / KB)
    }
}

pub fn cut(text: &str, most: usize) -> String {
    let short: String = text.chars().filter(|c| !c.is_control()).take(most).collect();
    if text.chars().count() > most { format!("{}\u{2026}", short.trim_end()) } else { short }
}

/// The scales a weather piece can show, the first unless told otherwise.
const DEGREES: [&str; 2] = ["c", "f"];
const WINDS: [&str; 4] = ["ms", "kmh", "mph", "knots"];

/// From tenths of a degree Celsius.
fn degrees(tenths: i32, p: &Piece) -> String {
    let c = tenths as f32 / 10.0;
    let n = if p.word("unit", &DEGREES) == "f" { c * 1.8 + 32.0 } else { c }.round() as i32;
    format!("{}{}\u{b0}", if n < 0 { "\u{2212}" } else { "" }, n.abs())
}

/// From tenths of a metre a second.
fn wind(tenths: i32, p: &Piece) -> String {
    let (by, name) = match p.word("wind_unit", &WINDS) {
        "kmh" => (3.6, "km/h"),
        "mph" => (2.236_94, "mph"),
        "knots" => (1.943_84, "knots"),
        _ => (1.0, "m/s"),
    };
    format!("{:.0} {name}", tenths as f32 / 10.0 * by)
}

fn wind_from(degrees: i32) -> &'static str {
    ["north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west"][((degrees as f32 / 45.0).round() as usize) % 8]
}

fn report<'a>(town: &Town, k: &'a Known) -> Option<&'a Report> {
    k.weather.iter().find(|r| r.place == (town.lat, town.lon))
}

/// What the pointer finds on a weather piece: a few hours and days, one a line, its columns apart
/// by tabs.
pub fn forecast(p: &Piece, k: &Known) -> Option<String> {
    let town = Town::of(p)?;
    let r = report(&town, k);
    let mut all = vec![[town.name.as_str(), &town.region, &town.country].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join(", ")];
    let words = |s: Option<weather::Sky>| s.map(|s| s.words()).unwrap_or_default();
    if let Some((r, now)) = r.and_then(|r| Some((r, r.now.as_ref()?))) {
        let from = now.from.map(|d| format!(" from the {}", wind_from(d))).unwrap_or_default();
        all.push(format!("{} {}, wind {}{from}", degrees(now.temp, p), words(now.sky), wind(now.wind, p)));
        let chance = |s: &weather::Slot| s.chance.map(|c| format!("\t{c}%")).unwrap_or_default();
        all.extend(now.chance.map(|c| format!("Chance of rain {c}%")));
        all.push(String::new());
        all.extend(r.hours.iter().map(|h| format!("{}\t{}\t{}{}", weather::clock_text(h.at), degrees(h.temp, p), words(h.sky), chance(h))));
        all.push(String::new());
        let today = now.at.div_euclid(24 * 3600);
        all.extend(r.days.iter().map(|d| {
            let rain = d.rain.filter(|n| *n > 0).map(|n| format!(", {}.{} mm", n / 10, n % 10)).unwrap_or_default();
            format!("{}\t{} / {}\t{}{rain}", if d.day == today { "Today" } else { weather::weekday(d.day) }, degrees(d.high, p), degrees(d.low, p), words(d.sky))
        }));
        all.push(String::new());
        all.extend(r.old.map(|at| format!("Asked for at {}", weather::clock_text(at))));
    } else if r.is_none_or(|r| r.trouble.is_empty()) {
        all.push("There is no forecast yet.".into());
    }
    all.extend(r.map(|r| r.trouble.clone()).filter(|t| !t.is_empty()));
    all.push(weather::CREDIT.into());
    Some(all.join("\n"))
}

/// What is pressed on a piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tap {
    Left,
    Right,
    Middle,
    /// Notches, away from the user is positive.
    Wheel(i32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Nothing,
    Do(Do),
    /// Lines to choose from. An empty one is a dividing line.
    Menu(Vec<(String, Option<Do>)>),
}

/// What a press does, for every target but apps, tray icons, the clock and Start.
pub fn tap(target: &Target, tap: Tap, k: &Known) -> Then {
    let line = |text: &str, what: Do| (text.to_string(), Some(what));
    let picked = |on: bool, text: &str| if on { format!("{text}  \u{2713}") } else { text.to_string() };
    let panel = |p: SystemPanel| Then::Do(Do::Panel(p));
    match (target, tap) {
        (_, Tap::Wheel(0)) => Then::Nothing,
        (Target::Control(c), t) => match (c, t) {
            (Control::Volume, Tap::Wheel(n)) => Then::Do(Do::Volume(n)),
            (Control::Volume, Tap::Middle) => Then::Do(Do::Mute),
            (Control::Volume, Tap::Right) => panel(SystemPanel::SoundSettings),
            (Control::Network, Tap::Right) => panel(SystemPanel::NetworkSettings),
            (Control::Battery, Tap::Right) => panel(SystemPanel::BatterySettings),
            (Control::Volume | Control::Network | Control::Battery, Tap::Left) => panel(SystemPanel::QuickSettings),
            (Control::Brightness, Tap::Wheel(n)) => Then::Do(Do::Brighter(n > 0)),
            (Control::Brightness, Tap::Left | Tap::Right) => Then::Menu(vec![line("Brighter", Do::Brighter(true)), line("Darker", Do::Brighter(false)), (String::new(), None), line("More in Ace Rig", Do::Rig("switches"))]),
            (Control::Power, Tap::Wheel(n)) => {
                let now = POWERS.iter().position(|p| Some(*p) == k.power.as_deref()).unwrap_or(1) as i32;
                let to = (now + n.signum()).clamp(0, 2);
                if to == now { Then::Nothing } else { Then::Do(Do::Power(POWERS[to as usize].into())) }
            }
            (Control::Power, Tap::Left | Tap::Right) => Then::Menu(POWERS.iter().rev().map(|p| line(&picked(k.power.as_deref() == Some(*p), power_name(p)), Do::Power(p.to_string()))).collect()),
            (Control::Mode, Tap::Left | Tap::Right) => {
                let mut all: Vec<_> = k.modes.iter().map(|m| line(&picked(m.0 == k.mode, &m.1), Do::Mode(m.0.clone()))).collect();
                all.push(line(&picked(k.mode.is_empty(), "None"), Do::Mode(String::new())));
                all.extend([(String::new(), None), line("Change what they do", Do::Rig("gaming"))]);
                Then::Menu(all)
            }
            (Control::Wsl, Tap::Left | Tap::Right) => Then::Do(Do::Rig("distros")),
            _ => Then::Nothing,
        },
        (Target::Stats, Tap::Left) => Then::Do(Do::TaskManager),
        (Target::Stats, Tap::Right) => Then::Do(Do::Rig("overview")),
        (Target::Media(to), Tap::Left) if k.media.is_some() => Then::Do(Do::Media(*to)),
        (Target::Desktop(n), Tap::Left) if *n != k.desktop => Then::Do(Do::Desktop(*n, k.desktop)),
        (Target::Desktop(_), Tap::Wheel(n)) => {
            // Rolling towards the user goes on, as in a list.
            let to = k.desktop as i32 - n.signum();
            if (0..k.desktops.len() as i32).contains(&to) { Then::Do(Do::Desktop(to as usize, k.desktop)) } else { Then::Nothing }
        }
        (Target::Desktop(_), Tap::Right) => {
            let mut all = vec![line("Show all windows", Do::Chord(Chord::Overview)), line("New desktop", Do::Chord(Chord::NewDesktop))];
            if k.desktops.len() > 1 {
                all.push(line("Close the desktop you are on", Do::Chord(Chord::CloseDesktop)));
            }
            Then::Menu(all)
        }
        (Target::Chord(c), Tap::Left) => Then::Do(Do::Chord(*c)),
        (Target::Bin, Tap::Left) => Then::Do(Do::Open(BIN.into())),
        (Target::Bin, Tap::Right) => {
            let mut all = vec![line("Open", Do::Open(BIN.into()))];
            if k.bin != Some(false) {
                all.push(line("Empty Recycle Bin", Do::EmptyBin));
            }
            Then::Menu(all)
        }
        (Target::Weather, Tap::Left | Tap::Right) => Then::Menu(vec![line("Choose the town in Ace Rig", Do::Rig("dock")), (String::new(), None), line(weather::CREDIT, Do::Link("met"))]),
        (Target::Folder { path, newest }, Tap::Left) => Then::Do(Do::Folder { path: path.clone(), newest: *newest }),
        (Target::Folder { path, .. }, Tap::Right | Tap::Middle) => Then::Do(Do::OpenFolder(path.clone())),
        _ => Then::Nothing,
    }
}

/// The Recycle Bin, as Windows' shell knows it.
pub const BIN: &str = "shell:RecycleBinFolder";

pub fn app_picture(id: &str) -> String {
    format!("app:{}", id.to_lowercase())
}

pub fn tray_picture(id: &str) -> String {
    format!("tray:{id}")
}

/// A tray icon of Ace Rig itself, among those read from Windows' tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ours {
    No,
    /// The processor or memory chart. Windows only hands out the last picture it saved, so on
    /// the dock it would stand still, often empty. The stats piece shows the same, live.
    Chart,
    /// The mark that opens the menu. It gets the program's own icon, not a saved frame.
    Mark,
}

/// The names the charts' icons begin with, as `lib.rs` gives them. The last is what the
/// processor's was called at first: Windows remembers an icon by the name it first had, and
/// that is all the dock is told of it while the taskbar is hidden.
pub const CHART_TIPS: [&str; 3] = ["Processor", "Memory", "CPU"];

pub fn ours(program: &str, tooltip: &str, me: &str) -> Ours {
    if me.is_empty() || !program.eq_ignore_ascii_case(me) {
        Ours::No
    } else if CHART_TIPS.iter().any(|t| tooltip.starts_with(t)) {
        Ours::Chart
    } else {
        Ours::Mark
    }
}

/// What is behind the sign of the Start key, how fast Windows' colours go round there, and the
/// tone of the sign. The first of each unless told otherwise.
pub const BACKS: [&str; 3] = ["none", "windows", "accent"];
/// The same for the bin, where "plain" is Windows' own picture of it.
pub const BIN_BACKS: [&str; 4] = ["windows", "accent", "none", "plain"];
pub const MOTIONS: [&str; 3] = ["slow", "still", "lively"];
pub const CONTRASTS: [&str; 3] = ["auto", "light", "dark"];

/// How a piece wants its key: Start or the bin.
fn key_look(p: &Piece, backs: &[&'static str]) -> Start {
    let back = match p.word("back", backs) {
        "windows" => Back::Windows,
        "accent" => Back::Accent,
        _ => Back::None,
    };
    let turn_ms = match p.word("motion", &MOTIONS) {
        "still" => 0,
        "lively" => 5000,
        _ => 16_000,
    };
    let light = match p.word("contrast", &CONTRASTS) {
        "light" => Some(true),
        "dark" => Some(false),
        _ => None,
    };
    Start { back, turn_ms, light, radius: p.skin.radius }
}

/// The name of an app: beside its icon under the pointer, always beside it, or not at all.
pub const LABELS: [&str; 3] = ["hover", "beside", "none"];

/// What a screen reader says of a cell: its name and what its marks show.
pub fn spoken(c: &Cell, target: &Target) -> String {
    let mut all = vec![c.name.clone()];
    if let Target::App(_) = target {
        match c.marks.open {
            0 => {}
            1 => all.push("1 window".into()),
            n => all.push(format!("{n} windows")),
        }
        if c.marks.active {
            all.push("in front".into());
        }
        if c.marks.attention {
            all.push("wants attention".into());
        }
        if c.marks.badge > 0 {
            all.push(format!("{} new", c.marks.badge));
        }
        all.extend(c.marks.progress.map(|p| format!("{p}% done")));
    }
    if matches!(target, Target::Desktop(_)) && c.marks.active {
        all.push("in view".into());
    }
    all.join(", ")
}

/// The cells of one piece. None for a kind this version does not draw.
pub fn put(p: &Piece, f: &Facts, side: bool) -> Vec<(Cell, Target)> {
    let cell = |key: &str, face: Face, name: &str| Cell { key: key.into(), face, name: name.into(), marks: Marks::default() };
    match p.kind.as_str() {
        "apps" => {
            let (pinned, running) = match p.word("which", &["all", "pinned", "running"]) {
                "pinned" => (true, false),
                "running" => (false, true),
                _ => (true, true),
            };
            f.apps
                .iter()
                .filter(|a| (pinned && a.pinned) || (running && !a.windows.is_empty()))
                .flat_map(|a| {
                    let marks = Marks {
                        open: if p.flag("dots", true) { a.windows.len() } else { 0 },
                        active: a.active,
                        attention: a.attention,
                        faint: false,
                        badge: if p.flag("badges", true) { a.badge } else { 0 },
                        progress: a.progress.filter(|_| p.flag("progress", true)),
                    };
                    let icon = Cell { marks, ..cell(&a.id, Face::Picture(app_picture(&a.id)), &a.name) };
                    // Down a side there is no room beside an icon.
                    let text = (!side && p.word("labels", &LABELS) == "beside").then(|| cell(&format!("{}/text", a.id), Face::Text(vec![cut(&a.name, 20)]), ""));
                    [Some(icon), text].into_iter().flatten().map(move |c| (c, Target::App(a.id.clone())))
                })
                .collect()
        }
        "tray" => {
            let hidden = p.flag("hidden", false);
            let mut all: Vec<_> = f.tray.iter().filter(|t| hidden || !t.hidden).map(|t| (cell(&t.id, Face::Picture(tray_picture(&t.id)), &t.name), Target::Tray(t.id.clone()))).collect();
            if !hidden && f.tray.iter().any(|t| t.hidden) {
                let more = (cell("hidden", Face::Text(vec!["\u{2026}".into()]), "Hidden icons"), Target::HiddenTray);
                all.insert(0, more);
            }
            all
        }
        "clock" => {
            let lines = if p.flag("date", true) { f.clock.clone() } else { f.clock.iter().take(1).cloned().collect() };
            if lines.is_empty() {
                return Vec::new();
            }
            let name = lines.join(", ");
            // Down a side there is only room for the two below each other.
            let lines = if side || p.flag("stacked", false) { lines } else { vec![lines.join("  ")] };
            vec![(cell("clock", Face::Text(lines), &name), Target::Clock)]
        }
        "launcher" => vec![(cell("start", Face::Start(key_look(p, &BACKS)), "Start"), Target::Start)],
        "search" => vec![(cell("search", Face::Sign(sign::SEARCH), "Search"), Target::Chord(Chord::Search))],
        "overview" => vec![(cell("overview", Face::Sign(sign::OVERVIEW), "All windows and desktops"), Target::Chord(Chord::Overview))],
        "peek" => vec![(cell("peek", Face::Sign(sign::DESKTOP), "Show the desktop"), Target::Chord(Chord::ShowDesktop))],
        "controls" => CONTROLS
            .iter()
            .filter(|c| p.flag(c.0, c.2))
            .filter_map(|c| Some((c, control(c.1, &f.known)?)))
            .flat_map(|((key, which, _), (sign, faint, number, name))| {
                let icon = Cell { marks: Marks { faint, ..Marks::default() }, ..cell(key, Face::Sign(sign), &name) };
                let text = number.filter(|_| p.flag("numbers", false)).map(|n| cell(&format!("{key}/text"), Face::Text(vec![percent(n as u32)]), ""));
                [Some(icon), text].into_iter().flatten().map(move |c| (c, Target::Control(*which)))
            })
            .collect(),
        "stats" => {
            let s = f.known.stats;
            let part = |n: Option<u32>| n.map_or("\u{2007}\u{2007}\u{2013}".to_string(), percent);
            // Two lines of the network are as long as they are, so they come last.
            let all = [
                ("cpu", true, "CPU", part(s.map(|s| s.cpu)), "Processor"),
                ("memory", true, "RAM", part(s.map(|s| s.memory)), "Memory"),
                ("gpu", false, "GPU", part(s.and_then(|s| s.gpu)), "Graphics card"),
                ("disk", false, "Disk", part(s.map(|s| s.disk)), "Windows' drive, in use"),
            ];
            let mut cells: Vec<_> = all
                .into_iter()
                .filter(|a| p.flag(a.0, a.1))
                .map(|(key, _, short, now, long)| {
                    let name = format!("{long} {}", now.trim_start_matches('\u{2007}'));
                    let lines = if side || p.flag("stacked", false) { vec![short.to_string(), now] } else { vec![format!("{short} {now}")] };
                    (cell(key, Face::Text(lines), &name), Target::Stats)
                })
                .collect();
            if p.flag("net", false) {
                let (down, up) = s.map_or((0, 0), |s| (s.down, s.up));
                let lines = vec![format!("\u{2193} {}", speed(down)), format!("\u{2191} {}", speed(up))];
                cells.push((cell("net", Face::Text(lines), "Network, down and up"), Target::Stats));
            }
            cells
        }
        "media" => {
            let button = |key: &str, sign: char, name: &str, to: i32, on: bool| (Cell { marks: Marks { faint: !on, ..Marks::default() }, ..cell(key, Face::Sign(sign), name) }, Target::Media(to));
            // A sign stays while nothing plays: an empty group would never come out again.
            let Some(m) = &f.known.media else { return vec![button("play", sign::MUSIC, "Nothing is playing", 0, false)] };
            let what = if m.artist.is_empty() { m.title.clone() } else { format!("{} \u{2013} {}", m.title, m.artist) };
            let play = button("play", if m.playing { sign::PAUSE } else { sign::PLAY }, &format!("{}: {what}", if m.playing { "Pause" } else { "Play" }), 0, true);
            let more = p.flag("buttons", true);
            // Down a side its name is shown at the button only.
            let title = (!side && p.flag("title", true)).then(|| (cell("title", Face::Text(vec![cut(&what, 32)]), &what), Target::Media(0)));
            let back = more.then(|| button("back", sign::BACK, "Back", -1, m.back));
            let next = more.then(|| button("next", sign::NEXT, "Next", 1, m.next));
            [back, Some(play), next, title].into_iter().flatten().collect()
        }
        "desktops" => {
            let k = &f.known;
            if k.desktops.is_empty() {
                return vec![(cell("overview", Face::Sign(sign::OVERVIEW), "All windows and desktops"), Target::Chord(Chord::Overview))];
            }
            k.desktops
                .iter()
                .enumerate()
                .map(|(n, own)| {
                    let here = n == k.desktop;
                    let name = if own.is_empty() { format!("Desktop {}", n + 1) } else { own.clone() };
                    let shown = if p.flag("names", false) && !side { cut(&name, 16) } else { (n + 1).to_string() };
                    let marks = Marks { open: here as usize, active: here, faint: !here, ..Marks::default() };
                    (Cell { marks, ..cell(&n.to_string(), Face::Text(vec![shown]), &name) }, Target::Desktop(n))
                })
                .collect()
        }
        "bin" => {
            let full = f.known.bin.unwrap_or(false);
            let face = if plain_bin(p) { Face::Picture(bin_picture(full).into()) } else { Face::Bin(key_look(p, &BIN_BACKS), full) };
            vec![(cell("bin", face, if full { "Recycle Bin" } else { "Recycle Bin, empty" }), Target::Bin)]
        }
        "weather" => {
            // It stays without a town, or it could not be found to be given one.
            let Some(town) = Town::of(p) else { return vec![(cell("town", Face::Text(vec!["Town?".into()]), "Weather: choose a town in Ace Rig"), Target::Weather)] };
            let Some((r, now)) = report(&town, &f.known).and_then(|r| Some((r, r.now.as_ref()?))) else {
                return vec![(cell("now", Face::Text(vec!["\u{2013}\u{b0}".into()]), &format!("{}: no forecast yet", town.name)), Target::Weather)];
            };
            let mut lines = vec![degrees(now.temp, p)];
            let mut name = format!("{}: {}", town.name, lines[0]);
            name.extend(now.sky.map(|s| format!(", {}", s.words())));
            if let Some(d) = r.days.first() {
                name += &format!(". Today {} to {}", degrees(d.low, p), degrees(d.high, p));
                lines.extend(p.flag("range", true).then(|| format!("{} / {}", degrees(d.high, p), degrees(d.low, p))));
            }
            let mut more = Vec::new();
            if let Some(c) = now.chance.filter(|_| p.flag("rain", true)) {
                more.push(("rain", format!("{c}%"), format!("Chance of rain {c}%")));
            }
            if p.flag("wind", false) {
                more.push(("wind", wind(now.wind, p), "Wind".to_string()));
            }
            // Down a side there is only room for them below each other.
            let lines = if side || p.flag("stacked", false) { lines } else { vec![lines.join("  ")] };
            let icon = now.sky.map(|s| cell("sky", Face::Picture(s.picture()), &name));
            [icon, Some(cell("now", Face::Text(lines), &name))].into_iter().flatten().chain(more.into_iter().map(|(key, text, name)| cell(key, Face::Text(vec![text]), &name))).map(|c| (c, Target::Weather)).collect()
        }
        "folder" => folder_of(p)
            .map(|path| {
                let name = path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path);
                (cell("folder", Face::Picture(folder_picture(path)), name), Target::Folder { path: path.into(), newest: p.word("sort", &["newest", "name"]) == "newest" })
            })
            .into_iter()
            .collect(),
        "text" => {
            let text = cut(p.options.get("text").and_then(|t| t.as_str()).unwrap_or("Text"), 40);
            if text.trim().is_empty() { Vec::new() } else { vec![(cell("text", Face::Text(vec![text.clone()]), &text), Target::None)] }
        }
        "spacer" => vec![(cell("space", Face::Space(p.number("size", 12, 1, 400)), ""), Target::None)],
        "divider" => vec![(cell("line", Face::Divider, ""), Target::None)],
        _ => Vec::new(),
    }
}

/// All of a group: its cells with the piece each belongs to. A divider with nothing on one side
/// of it is left out, as when a piece beside it has nothing to show.
pub fn group(pieces: &[Piece], f: &Facts, side: bool) -> Vec<(Cell, Target, usize)> {
    let mut all: Vec<(Cell, Target, usize)> = Vec::new();
    for (n, p) in pieces.iter().enumerate() {
        for (c, t) in put(p, f, side) {
            let after_nothing = !all.last().is_some_and(|l| l.0.face != Face::Divider);
            if c.face != Face::Divider || !after_nothing {
                all.push((c, t, n));
            }
        }
    }
    while all.last().is_some_and(|l| l.0.face == Face::Divider) {
        all.pop();
    }
    all
}

/// The sign on the Start button, four squares, so that no picture of Windows' own is used.
/// Light or dark, with a thin line of the other tone around each square that ends softly: so it
/// is seen on anything, also on a tile of several colours.
pub fn start_mark(side: u32, light: bool) -> super::pixels::Pixels {
    let mut data = vec![0u8; (side * side * 4) as usize];
    let (edge, gap) = ((side / 6) as i32, (side / 16).max(1) as i32);
    let (mid, line) = ((side / 2) as i32, (side / 40).max(1) as i32);
    let (ink, other): (u8, f32) = if light { (0xf3, 16.0) } else { (0x12, 245.0) };
    // How far a place is outside the squares along one way. 0 is in one.
    let out = |v: i32| if v < mid { (edge - v).max(v - (mid - gap)).max(0) } else { (mid + gap - v).max(v - (side as i32 - edge - 1)).max(0) };
    for y in 0..side as i32 {
        for x in 0..side as i32 {
            let away = out(x).max(out(y));
            // Solid, then the line, then half as much once more.
            let (tone, alpha) = match away {
                0 => (ink as f32, 1.0),
                a if a <= line => (other, 0.6),
                a if a <= line * 2 => (other, 0.25),
                _ => continue,
            };
            let at = ((y as u32 * side + x as u32) * 4) as usize;
            // With its alpha multiplied in, as every picture here.
            let v = (tone * alpha).round() as u8;
            data[at..at + 4].copy_from_slice(&[v, v, v, (255.0 * alpha).round() as u8]);
        }
    }
    super::pixels::Pixels { width: side, height: side, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_ace_rigs_own_tray_icons() {
        let me = r"C:\Apps\Ace Rig\ace-rig.exe";
        assert_eq!(ours(r"c:\apps\ace rig\ace-rig.exe", "Processor: 23%, WSL 1%", me), Ours::Chart);
        assert_eq!(ours(me, "Memory: 16.2 of 32 GB", me), Ours::Chart);
        assert_eq!(ours(me, "Ace Rig\nWSL stopped", me), Ours::Mark);
        assert_eq!(ours(r"C:\other.exe", "Memory: 1 GB", me), Ours::No);
        assert_eq!(ours("", "Memory", ""), Ours::No);
    }

    #[test]
    fn knows_the_charts_by_the_names_an_older_ace_rig_gave_them() {
        let me = r"C:\Apps\Ace Rig\ace-rig.exe";
        // As Windows saved it, and as it read while that version ran.
        assert_eq!(ours(me, "CPU", me), Ours::Chart);
        assert_eq!(ours(me, "CPU: WSL 2% of PC, PC total 14%", me), Ours::Chart);
        assert_eq!(ours(me, "Memory: WSL 1.2 GB, PC 9.0 of 32 GB", me), Ours::Chart);
        assert_eq!(ours(r"C:\other.exe", "CPU", me), Ours::No);
        assert_eq!(ours(me, "Ace Rig", me), Ours::Mark);
    }
    use serde_json::json;

    fn piece(kind: &str, options: serde_json::Value) -> Piece {
        serde_json::from_value(json!({ "kind": kind, "options": options })).unwrap()
    }

    fn facts() -> Facts {
        let app = |id: &str, pinned: bool, windows: &[isize]| App { id: id.into(), name: id.into(), pinned, windows: windows.into(), ..App::default() };
        let tray = |id: &str, hidden| Tray { id: id.into(), name: id.into(), hidden };
        Facts { apps: vec![app("Mail", true, &[]), app("web", true, &[1, 2]), app("chat", false, &[3])], tray: vec![tray("a", false), tray("b", true)], clock: vec!["12:30".into(), "2/1/2026".into()], ..Facts::default() }
    }

    fn keys(all: &[(Cell, Target)]) -> Vec<&str> {
        all.iter().map(|c| c.0.key.as_str()).collect()
    }

    #[test]
    fn apps_as_the_user_wants_them() {
        let f = facts();
        let of = |which: &str| put(&piece("apps", json!({ "which": which })), &f, false);
        assert_eq!(keys(&of("all")), ["Mail", "web", "chat"]);
        assert_eq!(keys(&of("pinned")), ["Mail", "web"]);
        assert_eq!(keys(&of("running")), ["web", "chat"]);
        assert_eq!(of("all")[1].0.marks.open, 2);
        assert_eq!(of("all")[0].0.face, Face::Picture("app:mail".into()));
        assert_eq!(put(&piece("apps", json!({ "dots": false })), &f, false)[1].0.marks.open, 0);
    }

    #[test]
    fn hidden_tray_icons_are_behind_a_button() {
        let f = facts();
        assert_eq!(keys(&put(&piece("tray", json!({})), &f, false)), ["hidden", "a"]);
        assert_eq!(keys(&put(&piece("tray", json!({ "hidden": true })), &f, false)), ["a", "b"]);
    }

    #[test]
    fn the_clock_stands_in_two_lines_down_a_side() {
        let f = facts();
        let lines = |options, side| match &put(&piece("clock", options), &f, side)[0].0.face {
            Face::Text(l) => l.clone(),
            _ => panic!(),
        };
        assert_eq!(lines(json!({}), true), ["12:30", "2/1/2026"]);
        assert_eq!(lines(json!({}), false), ["12:30  2/1/2026"]);
        assert_eq!(lines(json!({ "date": false }), false), ["12:30"]);
    }

    #[test]
    fn dividers_never_stand_alone() {
        let f = facts();
        let of = |kinds: &[&str]| group(&kinds.iter().map(|k| Piece::of(k)).collect::<Vec<_>>(), &f, false).iter().map(|c| c.0.key.clone()).collect::<Vec<_>>();
        assert_eq!(of(&["divider", "launcher", "divider", "folder", "divider", "clock", "divider"]), ["start", "line", "clock"]);
        assert!(of(&["divider", "later"]).is_empty());
    }

    fn known() -> Known {
        Known {
            volume: Some(Volume { percent: 40, muted: false }),
            network: Some(Network::Internet),
            power: Some("balanced".into()),
            modes: vec![("gaming".into(), "Gaming".into()), ("quiet".into(), "Quiet".into())],
            wsl: Some(false),
            desktops: vec![String::new(), "Work".into(), String::new()],
            desktop: 1,
            ..Known::default()
        }
    }

    #[test]
    fn controls_show_what_there_is_and_leave_out_the_rest() {
        let f = Facts { known: known(), ..Facts::default() };
        let all = |options| put(&piece("controls", options), &f, false);
        // No battery in this PC, and the last two only when asked for.
        assert_eq!(keys(&all(json!({}))), ["volume", "network", "brightness", "power"]);
        assert_eq!(keys(&all(json!({ "network": false, "mode": true, "wsl": true, "numbers": true }))), ["volume", "volume/text", "brightness", "power", "mode", "wsl"]);
        assert!(all(json!({ "wsl": true })).last().unwrap().0.marks.faint);
        assert_eq!(all(json!({}))[0].0.name, "Volume 40%");
        let battery = |percent, charging| battery_sign(Battery { percent, charging, plugged_in: charging }) as u32;
        assert_eq!([battery(0, false), battery(96, false), battery(100, true), battery(50, true)], [0xe850, 0xe83f, 0xea93, 0xe85f]);
    }

    #[test]
    fn a_piece_asks_only_for_what_it_shows() {
        let of = |kind: &str, options| needs(&piece(kind, options));
        assert_eq!(of("controls", json!({})), need::SYSTEM | need::POWER);
        assert_eq!(of("controls", json!({ "volume": false, "network": false, "battery": false, "power": false, "mode": true })), need::MODE);
        for kind in ["apps", "clock", "tray", "launcher", "spacer", "divider", "search", "overview", "peek", "folder", "text"] {
            assert_eq!(of(kind, json!({})), 0, "{kind}");
        }
    }

    #[test]
    fn a_piece_that_knows_nothing_yet_is_there_all_the_same() {
        // Or a hidden group with only that would never come out, and nobody would look.
        for kind in ["stats", "media", "desktops", "bin", "search", "overview", "peek", "weather"] {
            for side in [false, true] {
                let all = put(&Piece::of(kind), &Facts::default(), side);
                assert!(all.iter().any(|c| c.1 != Target::None), "{kind}");
            }
        }
    }

    #[test]
    fn stats_do_not_move_when_a_number_gets_longer() {
        let with = |cpu, side| match &put(&piece("stats", json!({ "memory": false })), &Facts { known: Known { stats: Some(crate::dock::pc::Stats { cpu, ..Default::default() }), ..Known::default() }, ..Facts::default() }, side)[0].0.face {
            Face::Text(l) => l.clone(),
            _ => panic!(),
        };
        assert_eq!(with(7, false)[0].chars().count(), with(100, false)[0].chars().count());
        assert_eq!(with(100, true), ["CPU", "100%"]);
        assert_eq!([speed(0), speed(1536), speed(5 << 20), speed(50 << 20)], ["0 KB/s", "2 KB/s", "5.0 MB/s", "50 MB/s"]);
    }

    #[test]
    fn labels_and_signs_of_apps() {
        let mut f = facts();
        (f.apps[1].badge, f.apps[1].progress) = (3, Some(40));
        assert_eq!(keys(&put(&piece("apps", json!({ "labels": "beside" })), &f, false)), ["Mail", "Mail/text", "web", "web/text", "chat", "chat/text"]);
        assert_eq!(keys(&put(&piece("apps", json!({ "labels": "beside" })), &f, true)), ["Mail", "web", "chat"]);
        let web = |options| put(&piece("apps", options), &f, false)[1].0.marks;
        assert_eq!((web(json!({})).badge, web(json!({})).progress), (3, Some(40)));
        assert_eq!((web(json!({ "badges": false, "progress": false })).badge, web(json!({ "progress": false })).progress), (0, None));
        let (c, t) = &put(&Piece::of("apps"), &f, false)[1];
        assert_eq!(spoken(c, t), "web, 2 windows, 3 new, 40% done");
    }

    #[test]
    fn presses_do_what_one_expects() {
        let k = known();
        let c = |c, t| tap(&Target::Control(c), t, &k);
        assert_eq!(c(Control::Volume, Tap::Wheel(-2)), Then::Do(Do::Volume(-2)));
        assert_eq!(c(Control::Volume, Tap::Middle), Then::Do(Do::Mute));
        assert_eq!(c(Control::Power, Tap::Wheel(1)), Then::Do(Do::Power("performance".into())));
        let Then::Menu(modes) = c(Control::Mode, Tap::Left) else { panic!() };
        assert_eq!(modes[0], ("Gaming".into(), Some(Do::Mode("gaming".into()))));
        assert!(modes[2].0.starts_with("None  "), "the one that is on is marked");
        // Pausing WSL is not offered, here as elsewhere.
        assert_eq!(c(Control::Wsl, Tap::Left), Then::Do(Do::Rig("distros")));
        assert_eq!(tap(&Target::Desktop(1), Tap::Left, &k), Then::Nothing, "already there");
        assert_eq!(tap(&Target::Desktop(0), Tap::Left, &k), Then::Do(Do::Desktop(0, 1)));
        assert_eq!(tap(&Target::Desktop(0), Tap::Wheel(-1), &k), Then::Do(Do::Desktop(2, 1)));
        assert_eq!(tap(&Target::Desktop(0), Tap::Wheel(-1), &Known { desktop: 2, ..k.clone() }), Then::Nothing);
        assert_eq!(tap(&Target::Media(0), Tap::Left, &k), Then::Nothing, "nothing plays");
        // The bin is only emptied from the menu, and Windows asks.
        assert_eq!(tap(&Target::Bin, Tap::Left, &k), Then::Do(Do::Open(BIN.into())));
        assert_eq!(c(Control::Volume, Tap::Wheel(0)), Then::Nothing);
    }

    #[test]
    fn the_weather_of_a_town() {
        use crate::dock::weather::{Slot, Whole};
        let town = |more: serde_json::Value| {
            let mut p = piece("weather", json!({ "town": "Oslo", "country": "NO", "region": "", "lat": 5991, "lon": 1075 }));
            p.options.extend(more.as_object().unwrap().clone());
            p
        };
        assert_eq!((needs(&piece("weather", json!({}))), needs(&town(json!({})))), (0, need::WEATHER));
        let slot = |at, temp| Slot { at, temp, sky: None, wind: 43, from: Some(317), chance: None };
        let whole = |day, low, high| Whole { day, low, high, sky: None, rain: Some(12) };
        let r = Report { place: (5991, 1075), now: Some(slot(3600, -4)), hours: vec![slot(7200, -26)], days: vec![whole(0, -50, 64), whole(1, 0, 10)], ..Report::default() };
        let with = |r: Vec<Report>, p: &Piece, side| put(p, &Facts { known: Known { weather: r, ..Known::default() }, ..Facts::default() }, side);
        let lines = |p: &Piece, side| with(vec![r.clone()], p, side).into_iter().map(|c| if let Face::Text(l) = c.0.face { l.join("|") } else { panic!() }).collect::<Vec<_>>();
        // Never "minus nothing".
        assert_eq!(lines(&town(json!({})), false), ["0\u{b0}  6\u{b0} / \u{2212}5\u{b0}"]);
        assert_eq!(lines(&town(json!({ "unit": "f", "wind": true, "wind_unit": "kmh" })), true), ["31\u{b0}|44\u{b0} / 23\u{b0}", "15 km/h"]);
        // Nothing yet, or only the weather of another town.
        assert_eq!(with(vec![Report { place: (1, 1), ..r.clone() }], &town(json!({})), false)[0].0.name, "Oslo: no forecast yet");
        let text = forecast(&town(json!({})), &Known { weather: vec![r.clone()], ..Known::default() }).unwrap();
        for part in ["Oslo, NO\n", "wind 4 m/s from the north-west", "\t\u{2212}3\u{b0}\t", "Today\t6\u{b0} / \u{2212}5\u{b0}\t, 1.2 mm", "Fri\t1\u{b0} / 0\u{b0}", "\nData from MET Norway"] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(forecast(&town(json!({})), &Known::default()).unwrap().contains("no forecast yet"));
        let Then::Menu(menu) = tap(&Target::Weather, Tap::Left, &Known::default()) else { panic!() };
        assert_eq!(menu.last().unwrap(), &("Data from MET Norway".to_string(), Some(Do::Link("met"))));
    }

    #[test]
    fn a_folder_has_to_be_on_a_drive() {
        let at = |path: &str| put(&piece("folder", json!({ "path": path })), &Facts::default(), false);
        assert_eq!(at(r"C:\Users\A\Downloads\")[0].0.name, "Downloads");
        assert!(at(r"\\server\share").is_empty() && at("shell:x").is_empty() && at("").is_empty());
    }

    #[test]
    fn the_start_sign_is_four_squares() {
        let m = start_mark(48, true);
        let solid = |x: u32, y: u32| m.data[((y * 48 + x) * 4 + 3) as usize] == 255;
        assert!(solid(12, 12) && solid(36, 12) && solid(12, 36) && solid(36, 36));
        assert!(!solid(24, 24) && !solid(24, 12) && !solid(0, 0));
    }

    #[test]
    fn the_start_sign_has_a_line_of_the_other_tone_around_it() {
        for (light, ink) in [(true, [255u8; 3]), (false, [0; 3])] {
            let m = start_mark(48, light);
            let at = |x: u32, y: u32| m.data[((y * 48 + x) * 4) as usize..][..4].to_vec();
            // Over the worst there is for it, the same tone as itself, the line still tells them apart.
            let over = |c: Vec<u8>| [(c[0] as u32 + ink[0] as u32 * (255 - c[3] as u32) / 255) as u8; 3];
            let (square, line) = (over(at(12, 12)), over(at(7, 12)));
            assert!(crate::colour::contrast(square, line) > 3.0, "{light}: {square:?} beside {line:?}");
            // All round each square, the middle too, and gone a little further out.
            assert!(at(12, 7)[3] > 100 && at(22, 12)[3] > 100 && at(40, 30)[3] > 100);
            assert_eq!((at(4, 12)[3], at(0, 0)[3]), (0, 0));
            assert!(m.data.chunks_exact(4).all(|c| c[0] <= c[3] && c[0] == c[1] && c[1] == c[2]), "multiplied, and no colour");
        }
    }

    #[test]
    fn the_start_key_is_as_it_was_until_it_is_told_otherwise() {
        let face = |options| put(&piece("launcher", options), &Facts::default(), true)[0].0.face.clone();
        assert_eq!(face(json!({})), Face::Start(Start { back: Back::None, turn_ms: 16_000, light: None, radius: 0 }));
        assert_eq!(face(json!({ "back": "windows", "motion": "lively", "contrast": "light" })), Face::Start(Start { back: Back::Windows, turn_ms: 5000, light: Some(true), radius: 0 }));
        assert_eq!(face(json!({ "back": "accent", "motion": "still", "contrast": "dark" })), Face::Start(Start { back: Back::Accent, turn_ms: 0, light: Some(false), radius: 0 }));
        // What is not one of the words is as if nothing had been said.
        assert_eq!(face(json!({ "back": "rainbow", "motion": 3, "contrast": "" })), face(json!({})));
        let mut p = piece("launcher", json!({ "back": "windows" }));
        p.skin.radius = 9;
        assert!(matches!(put(&p, &Facts::default(), false)[0].0.face, Face::Start(Start { radius: 9, .. })));
    }

    #[test]
    fn the_bin_is_our_own_unless_windows_is_asked_for() {
        let bin = |options, full| put(&piece("bin", options), &Facts { known: Known { bin: Some(full), ..Known::default() }, ..Facts::default() }, true)[0].0.clone();
        let ours = Start { back: Back::Windows, turn_ms: 16_000, light: None, radius: 0 };
        assert_eq!((bin(json!({}), false).face, bin(json!({}), true).face), (Face::Bin(ours, false), Face::Bin(ours, true)));
        assert_eq!((bin(json!({}), false).name.as_str(), bin(json!({}), true).name.as_str()), ("Recycle Bin, empty", "Recycle Bin"));
        assert_eq!(bin(json!({ "back": "accent", "motion": "still", "contrast": "dark" }), true).face, Face::Bin(Start { back: Back::Accent, turn_ms: 0, light: Some(false), radius: 0 }, true));
        assert_eq!(bin(json!({ "back": "none" }), true).face, Face::Bin(Start { back: Back::None, ..ours }, true));
        assert_eq!(bin(json!({ "back": "rainbow" }), true).face, Face::Bin(ours, true));
        // Windows' own, which has a picture for each state.
        assert_eq!((bin(json!({ "back": "plain" }), false).face, bin(json!({ "back": "plain" }), true).face), (Face::Picture("bin:empty".into()), Face::Picture("bin:full".into())));
        assert!(plain_bin(&piece("bin", json!({ "back": "plain" }))) && !plain_bin(&Piece::of("bin")) && !plain_bin(&piece("launcher", json!({ "back": "plain" }))));
        // Not known yet is as good as empty: nothing says there is something in it.
        assert!(matches!(put(&Piece::of("bin"), &Facts::default(), false)[0].0.face, Face::Bin(_, false)));
    }

    #[test]
    fn a_space_is_a_gap_of_its_size_with_nothing_drawn_or_pressed() {
        let space = |options| put(&piece("spacer", options), &Facts::default(), true);
        assert_eq!(space(json!({})), vec![(Cell { key: "space".into(), face: Face::Space(12), name: String::new(), marks: Marks::default() }, Target::None)]);
        assert_eq!(space(json!({ "size": 30 }))[0].0.face, Face::Space(30));
        assert_eq!((space(json!({ "size": 0 }))[0].0.face.clone(), space(json!({ "size": 9999 }))[0].0.face.clone()), (Face::Space(1), Face::Space(400)));
        // Between Start and the apps it stays, also where a divider would be left out.
        let kinds = |all: &[&str]| group(&all.iter().map(|k| Piece::of(k)).collect::<Vec<_>>(), &facts(), true).iter().map(|c| c.0.key.clone()).collect::<Vec<_>>();
        assert_eq!(kinds(&["launcher", "spacer", "apps", "divider", "bin"]), ["start", "space", "Mail", "web", "chat", "line", "bin"]);
    }
}
