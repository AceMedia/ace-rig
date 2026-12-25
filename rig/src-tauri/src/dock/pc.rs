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
        matches!(self, Do::Volume(_) | Do::Mute | Do::Media(_) | Do::Power(_) | Do::Desktop(..))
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
pub use os::Player;
#[cfg(windows)]
pub use os::Real;

#[cfg(windows)]
mod os {
    use super::*;
    use crate::dock::{shell, weather};
    use crate::{dock_tray, modes, monitors, power, quick, switches, AppState};
    use tauri::{AppHandle, Manager};
    use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Sessions, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_F4, VK_LEFT, VK_RIGHT, VK_TAB};
    use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHQUERYRBINFO};
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    pub struct Real {
        app: AppHandle,
        player: Player,
    }

    impl Real {
        pub fn new(app: &AppHandle) -> Real {
            Real { app: app.clone(), player: Player::default() }
        }
    }

    /// What plays, whichever app plays it.
    #[derive(Default)]
    pub struct Player {
        sessions: std::sync::Mutex<Option<Sessions>>,
    }

    impl Player {
        /// Windows' own list of what plays, for every app that tells Windows about it.
        fn sessions(&self) -> windows::core::Result<Sessions> {
            let mut kept = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = &*kept {
                return Ok(s.clone());
            }
            let s = Sessions::RequestAsync()?.join()?;
            *kept = Some(s.clone());
            Ok(s)
        }

        pub fn media(&self) -> Option<Media> {
            let now = self.look();
            if now.is_none() {
                // The service behind it may have started anew.
                *self.sessions.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            now
        }

        fn look(&self) -> Option<Media> {
            let s = self.sessions().ok()?.GetCurrentSession().ok()?;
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

        fn play(&self, to: i32) -> windows::core::Result<bool> {
            let s = self.sessions()?.GetCurrentSession()?;
            match to {
                0 => s.TryTogglePlayPauseAsync()?.join(),
                n if n < 0 => s.TrySkipPreviousAsync()?.join(),
                _ => s.TrySkipNextAsync()?.join(),
            }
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
                k.media = self.player.media();
            }
            if wants(need::DESKTOPS) {
                (k.desktops, k.desktop) = desktops();
            }
            if wants(need::BIN) {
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
                Do::Media(to) => match self.player.play(to) {
                    Ok(true) => Ok(()),
                    _ => Err("The app that plays did not take that.".into()),
                },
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
                Do::Link(name) => shell::visit(name),
                Do::EmptyBin => {
                    // Windows asks and shows how far it is. An answer of no is an error too.
                    unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), 0) };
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
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(stack(&path, true).is_err());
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