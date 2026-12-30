//! What the pieces know about the PC and do to it, apart from apps and the tray. The parts of Ace
//! Rig that already know and do these things are asked; nothing of them is written again here.
//!
//! Nobody asks while no piece that wants to know is in view: see `inform` in `host`.

use super::weather::{Place, Report};
use crate::dock_tray::{Battery, Network, SystemPanel, Volume};

/// What a piece wants to know, one bit each.
pub mod need {
    pub const SYSTEM: u32 = 1;
    pub const POWER: u32 = 2;
    pub const MODE: u32 = 4;
    pub const WSL: u32 = 8;
    pub const STATS: u32 = 16;
    pub const MEDIA: u32 = 32;
    pub const DESKTOPS: u32 = 64;
    pub const BIN: u32 = 128;
    pub const WEATHER: u32 = 256;
}

/// What was found when it was last looked for. None is not known, or not on this PC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Known {
    pub volume: Option<Volume>,
    pub network: Option<Network>,
    pub battery: Option<Battery>,
    /// "efficiency", "balanced" or "performance".
    pub power: Option<String>,
    /// The gaming modes with their names, and the one that is on or "".
    pub modes: Vec<(String, String)>,
    pub mode: String,
    /// Whether WSL runs. None where it is not set up.
    pub wsl: Option<bool>,
    pub stats: Option<Stats>,
    /// None while nothing plays.
    pub media: Option<Media>,
    /// The names of the virtual desktops, "" for one without, and which is in view.
    pub desktops: Vec<String>,
    pub desktop: usize,
    /// Whether something is in the Recycle Bin.
    pub bin: Option<bool>,
    /// One for each town on the dock.
    pub weather: Vec<Report>,
}

/// In percent, and bytes a second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub cpu: u32,
    pub memory: u32,
    pub gpu: Option<u32>,
    pub disk: u32,
    pub down: u64,
    pub up: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub back: bool,
    pub next: bool,
}

/// Windows' own shortcuts, which open what has no other public way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chord {
    Search,
    Overview,
    ShowDesktop,
    NewDesktop,
    CloseDesktop,
}

/// What a press on a piece asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// Steps of 2 percent.
    Volume(i32),
    Mute,
    Brighter(bool),
    Power(String),
    /// A gaming mode, or "" for none.
    Mode(String),
    /// Back, play or pause, next.
    Media(i32),
    /// Which desktop to go to, from which.
    Desktop(usize, usize),
    Chord(Chord),
    Panel(SystemPanel),
    TaskManager,
    /// Ace Rig's window, on one of its pages.
    Rig(&'static str),
    /// A file, a folder or a part of the shell, as a double click opens it.
    Open(String),
    /// Only if it is a folder.
    OpenFolder(String),
    /// A page on the internet, one of `weather::LINKS`.
    Link(&'static str),
    /// Windows asks first.
    EmptyBin,
    /// The list of what is in a folder, to choose from.
    Folder { path: String, newest: bool },
}

impl Do {
    /// Quick, and shown on the dock right after. The others may wait for a program or for the user.
    pub fn at_once(&self) -> bool {
        matches!(self, Do::Volume(_) | Do::Mute | Do::Power(_) | Do::Desktop(..))
    }
}

/// The PC. A stand-in takes its place in the tests.
pub trait Pc: Send + Sync {
    /// Looks for what `needs` says and leaves the rest of `known` as it is.
    fn look(&self, needs: u32, known: &mut Known);
    /// The towns whose weather a later look is to find.
    fn towns(&self, _places: Vec<Place>) {}
    fn act(&self, what: Do) -> Result<(), String>;
}

/// A folder as it is opened. The stroke at its end keeps Windows from taking a program of the same
/// name for it.
fn folder(path: &str) -> Result<String, String> {
    if !std::path::Path::new(path).is_dir() {
        return Err("That folder is not there.".into());
    }
    Ok(format!("{}\\", path.trim_end_matches(['\\', '/'])))
}

/// Something that is looked for only now and then.
#[derive(Default)]
struct Seldom(std::sync::Mutex<Option<std::time::Instant>>);

impl Seldom {
    fn due(&self, now: std::time::Instant, each: std::time::Duration) -> bool {
        let mut last = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let due = last.is_none_or(|l| now.saturating_duration_since(l) >= each);
        if due {
            *last = Some(now);
        }
        due
    }

    /// The next time in any case.
    fn soon(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// The lines of a folder's list: what each shows and what it opens. Folders and files alike, the
/// newest first or by name, without what is hidden.
pub fn stack(path: &str, newest: bool) -> Result<Vec<(String, String)>, String> {
    const MOST: usize = 40;
    let all = std::fs::read_dir(path).map_err(|e| format!("That folder cannot be read: {e}"))?;
    let mut found: Vec<(String, String, std::time::SystemTime)> = all
        .filter_map(|f| {
            let f = f.ok()?;
            let about = f.metadata().ok()?;
            let name = f.file_name().to_string_lossy().into_owned();
            (!hidden(&about) && !name.eq_ignore_ascii_case("desktop.ini")).then(|| (name, f.path().display().to_string(), about.modified().unwrap_or(std::time::UNIX_EPOCH)))
        })
        .collect();
    if newest {
        found.sort_by_key(|f| std::cmp::Reverse(f.2));
    } else {
        found.sort_by_key(|f| f.0.to_lowercase());
    }
    found.truncate(MOST);
    Ok(found.into_iter().map(|f| (f.0, f.1)).collect())
}

#[cfg(windows)]
fn hidden(about: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN_OR_SYSTEM: u32 = 2 | 4;
    about.file_attributes() & HIDDEN_OR_SYSTEM != 0
}

#[cfg(not(windows))]
fn hidden(_: &std::fs::Metadata) -> bool {
    false
}

/// The parts of Windows' list of virtual desktops: 16 bytes for each. Which is the one in view.
fn which(list: &[u8], now: &[u8]) -> (usize, usize) {
    let all: Vec<&[u8]> = list.chunks_exact(16).collect();
    (all.len(), all.iter().position(|d| *d == now).unwrap_or(0))
}

/// 16 bytes as Windows writes them in a key's name.
fn guid(b: &[u8]) -> String {
    let n = |r: std::ops::Range<usize>| b[r].iter().map(|v| format!("{v:02X}")).collect::<String>();
    let turned = |r: std::ops::Range<usize>| b[r].iter().rev().map(|v| format!("{v:02X}")).collect::<String>();
    format!("{{{}-{}-{}-{}-{}}}", turned(0..4), turned(4..6), turned(6..8), n(8..10), n(10..16))
}

#[cfg(windows)]
#[cfg(test)]
pub use os::playing;
#[cfg(windows)]
pub use os::Real;

#[cfg(windows)]
mod os {
    use super::*;
    use crate::dock::{shell, weather};
    use crate::{dock_tray, modes, monitors, power, quick, switches, AppState};
    use crate::dock::lanes::Asker;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;
    use tauri::{AppHandle, Manager};
    use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Sessions, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_F4, VK_LEFT, VK_RIGHT, VK_TAB};
    use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHQUERYRBINFO};
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    pub struct Real {
        app: AppHandle,
        bin: Seldom,
    }

    impl Real {
        pub fn new(app: &AppHandle) -> Real {
            Real { app: app.clone(), bin: Seldom::default() }
        }
    }

    /// Asking Windows about the bin reads the disk.
    const BIN_EACH: Duration = Duration::from_secs(10);

    /// Windows' own list of what plays, for every app that tells Windows about it.
    fn sessions() -> windows::core::Result<Sessions> {
        shell::keep_com()?;
        Sessions::RequestAsync()?.join()
    }

    /// What plays, whichever app plays it. An app that hangs holds up only the thread that asks,
    /// and there is one of those for all of Ace Rig.
    pub fn playing() -> Option<Media> {
        static ONE: OnceLock<Asker<Option<Media>>> = OnceLock::new();
        let one = ONE.get_or_init(|| {
            let mut kept: Option<Sessions> = None;
            Asker::new("dock-player", move || {
                kept = kept.take().or_else(|| sessions().ok());
                let now = kept.as_ref().and_then(look_at);
                if now.is_none() {
                    // The service behind it may have started anew.
                    kept = None;
                }
                now
            })
        });
        one.get(Duration::from_millis(250), Duration::from_secs(5)).flatten()
    }

    fn look_at(all: &Sessions) -> Option<Media> {
        let s = all.GetCurrentSession().ok()?;
        let about = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let now = s.GetPlaybackInfo().ok()?;
        let can = now.Controls().ok();
        let title = about.Title().ok()?.to_string();
        (!title.is_empty()).then(|| Media {
            title,
            artist: about.Artist().map(|a| a.to_string()).unwrap_or_default(),
            playing: now.PlaybackStatus().is_ok_and(|p| p == Status::Playing),
            back: can.as_ref().and_then(|c| c.IsPreviousEnabled().ok()).unwrap_or(false),
            next: can.as_ref().and_then(|c| c.IsNextEnabled().ok()).unwrap_or(false),
        })
    }

    /// Not by way of the thread that looks, which may be stuck. One press at a time, so that a
    /// player that hangs holds one thread and no more.
    fn press(to: i32) -> Result<(), String> {
        static PRESSING: AtomicBool = AtomicBool::new(false);
        const SILENT: &str = "The app that plays does not answer.";
        if PRESSING.swap(true, Ordering::SeqCst) {
            return Err(SILENT.into());
        }
        let (tell, told) = std::sync::mpsc::channel();
        let made = std::thread::Builder::new().name("dock-press".into()).spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let play = || {
                let s = sessions()?.GetCurrentSession()?;
                match to {
                    0 => s.TryTogglePlayPauseAsync()?.join(),
                    n if n < 0 => s.TrySkipPreviousAsync()?.join(),
                    _ => s.TrySkipNextAsync()?.join(),
                }
            };
            let done = play();
            PRESSING.store(false, Ordering::SeqCst);
            let _ = tell.send(matches!(done, Ok(true)));
        });
        if made.is_err() {
            PRESSING.store(false, Ordering::SeqCst);
        }
        match told.recv_timeout(Duration::from_secs(3)) {
            Ok(true) => Ok(()),
            Ok(false) => Err("The app that plays did not take that.".into()),
            Err(_) => Err(SILENT.into()),
        }
    }
    /// Explorer's own notes about the virtual desktops. There is no public way to list them; if
    /// these notes ever go, the piece falls back to one button for Windows' overview.
    fn desktops() -> (Vec<String>, usize) {
        const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
        let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY) else { return (Vec::new(), 0) };
        let bytes = |name: &str| key.get_raw_value(name).map(|v| v.bytes).unwrap_or_default();
        let list = bytes("VirtualDesktopIDs");
        let (n, at) = which(&list, &bytes("CurrentVirtualDesktop"));
        let name = |id: &[u8]| key.open_subkey(format!(r"Desktops\{}", guid(id))).ok().and_then(|k| k.get_value::<String, _>("Name").ok()).unwrap_or_default();
        (list.chunks_exact(16).take(n).map(name).collect(), at)
    }

    fn bin() -> Option<bool> {
        let mut about = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
        (unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut about) } >= 0).then_some(about.i64NumItems > 0)
    }

    fn stats(app: &AppHandle) -> Option<Stats> {
        let st = app.try_state::<AppState>()?;
        let s = st.snap.lock().ok()?;
        let part = |used: u64, whole: u64| if whole == 0 { 0 } else { (used as f64 / whole as f64 * 100.0).round() as u32 };
        // The first sample fills in the processors.
        (s.cores > 0).then(|| Stats {
            cpu: (s.host_cpu * 100.0).round() as u32,
            memory: part(s.host_mem_used, s.host_mem_total),
            gpu: s.gpu_seen.then(|| (s.gpu_load.clamp(0.0, 1.0) * 100.0).round() as u32),
            disk: part(s.host_disk_used, s.host_disk_total),
            down: s.host_net_rx as u64,
            up: s.host_net_tx as u64,
        })
    }

    fn wsl(app: &AppHandle) -> Option<bool> {
        let st = app.try_state::<AppState>()?;
        let s = st.snap.lock().ok()?;
        s.wsl_installed.then_some(s.wsl_running)
    }

    impl Pc for Real {
        fn look(&self, needs: u32, k: &mut Known) {
            let wants = |n: u32| needs & n != 0;
            if wants(need::SYSTEM) {
                let s = dock_tray::system_state();
                (k.volume, k.network, k.battery) = (s.volume, s.network, s.battery);
            }
            if wants(need::POWER) {
                let on_battery = dock_tray::system_state().battery.is_some_and(|b| !b.plugged_in);
                k.power = power::read_mode(on_battery).ok();
            }
            if wants(need::MODE) {
                // While one is being turned on the last answer stays.
                if let Some((on, all)) = modes::short(&self.app) {
                    (k.mode, k.modes) = (on, all);
                }
            }
            if wants(need::WSL) {
                k.wsl = wsl(&self.app);
            }
            if wants(need::STATS) {
                k.stats = stats(&self.app);
            }
            if wants(need::MEDIA) {
                k.media = playing();
            }
            if wants(need::DESKTOPS) {
                (k.desktops, k.desktop) = desktops();
            }
            if wants(need::BIN) && self.bin.due(std::time::Instant::now(), BIN_EACH) {
                k.bin = bin();
            }
            if wants(need::WEATHER) {
                let online = || dock_tray::system_state().network == Some(Network::Internet);
                k.weather = weather::station().look(weather::now(), weather::offset(), &online);
            }
        }

        fn towns(&self, places: Vec<Place>) {
            weather::station().want(places);
        }

        fn act(&self, what: Do) -> Result<(), String> {
            match what {
                Do::Volume(steps) => quick::volume_by(steps * 2),
                Do::Mute => quick::mute_other_way(),
                Do::Brighter(up) => monitors::step(up),
                Do::Power(mode) => quick::power_mode(self.app.clone(), mode),
                Do::Mode(id) => modes::choose(&self.app, &id, ""),
                Do::Media(to) => press(to),
                Do::Desktop(to, from) => {
                    let key = if to > from { VK_RIGHT } else { VK_LEFT };
                    (0..to.abs_diff(from)).try_for_each(|_| shell::chord(true, key))
                }
                Do::Chord(c) => match c {
                    Chord::Search => shell::chord(false, b'S' as u16),
                    Chord::Overview => shell::chord(false, VK_TAB),
                    Chord::ShowDesktop => shell::chord(false, b'D' as u16),
                    Chord::NewDesktop => shell::chord(true, b'D' as u16),
                    Chord::CloseDesktop => shell::chord(true, VK_F4),
                },
                Do::Panel(p) => dock_tray::open_system(p),
                Do::TaskManager => switches::task_manager(),
                Do::Rig(page) => {
                    crate::show_main(self.app.clone(), Some(page.into()));
                    Ok(())
                }
                Do::Open(path) => shell::start(&crate::dock::model::Pin { name: "That".into(), path, ..Default::default() }),
                Do::OpenFolder(path) => shell::start(&crate::dock::model::Pin { name: "That folder".into(), path: folder(&path)?, ..Default::default() }),
                Do::Link(name) => shell::visit(name),
                Do::EmptyBin => {
                    // Windows asks and shows how far it is. An answer of no is an error too.
                    unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), 0) };
                    self.bin.soon();
                    Ok(())
                }
                // The dock itself shows it.
                Do::Folder { .. } => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_what_can_be_seen_in_it() {
        let dir = std::env::temp_dir().join(format!("ace-rig-stack-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("b folder")).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for (name, at) in [("C.txt", None), ("a.txt", Some(old)), ("desktop.ini", None)] {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            if let Some(at) = at {
                f.set_modified(at).unwrap();
            }
        }
        let path = dir.display().to_string();
        let names = |newest| stack(&path, newest).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(names(false), ["a.txt", "b folder", "C.txt"]);
        assert_eq!(names(true).last().unwrap(), "a.txt");
        assert!(stack(&path, true).unwrap().iter().all(|f| f.1.starts_with(&path)));
        assert_eq!(folder(&path).unwrap(), format!("{path}\\"));
        let file = dir.join("a.txt").display().to_string();
        assert!(folder(&file).is_err() && stack(&file, true).is_err(), "a file is no folder");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(stack(&path, true).is_err());
    }

    #[test]
    fn some_things_are_looked_for_only_now_and_then() {
        use std::time::{Duration, Instant};
        let (s, now, ten) = (Seldom::default(), Instant::now(), Duration::from_secs(10));
        let looks = |from: u64| (from..from + 10).filter(|n| s.due(now + Duration::from_secs(*n), ten)).count();
        assert_eq!([looks(0), looks(10)], [1, 1]);
        assert!(!s.due(now + Duration::from_secs(19), ten));
        s.soon();
        assert!(s.due(now + Duration::from_secs(19), ten));
    }

    #[test]
    fn tells_which_desktop_is_in_view() {
        let list: Vec<u8> = (0..48).collect();
        assert_eq!(which(&list, &list[16..32]), (3, 1));
        assert_eq!(which(&list, &[]), (3, 0));
        assert_eq!(which(&[], &[]), (0, 0));
        assert_eq!(guid(&list[..16]), "{03020100-0504-0706-0809-0A0B0C0D0E0F}");
    }
}