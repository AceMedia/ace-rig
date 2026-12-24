//! Settings Windows keeps out of the way: File Explorer, the taskbar and gaming.
//!
//! Every value is read from Windows each time. Before Ace Rig changes a setting for the first
//! time it writes down what was there, including "nothing", and undo puts exactly that back.
//! What another program cannot change is shown locked, next to a way into Windows Settings.

use crate::controls::{Choice, Control, Kind};
use crate::reg::{Data, Reg, Root};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const END_TASK: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings";
const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
const CAPTURE: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
const DIRECTX: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const DIRECTX_ALL: &str = "DirectXUserGlobalSettings";
/// Windows 11's short menu is this component. A blank entry for it in the user's own part of
/// the registry leaves Explorer with the full menu.
const MENU: &str = r"Software\Classes\CLSID\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}";

const UNKNOWN: &str = "Windows keeps this setting in a way Ace Rig does not know, so it was left alone.";

const EXPLORER: &str = "File Explorer";
const TASKBAR: &str = "Taskbar";
const GAMING: &str = "Gaming";
const PER_APP: &str = "Graphics card for each app";

/// How a setting is kept.
enum How {
    /// A number for on and one for off, and which of them a missing value means.
    Flag { key: &'static str, name: &'static str, on: u32, off: u32, absent: bool },
    /// A number for each choice: (number, id, label).
    Pick { key: &'static str, name: &'static str, choices: &'static [(u32, &'static str, &'static str)], absent: &'static str },
    Menu,
    Pointer,
    /// One part of the DirectX settings text shared by all apps.
    DirectX(&'static str),
    /// Read only: hardware GPU scheduling.
    Scheduling,
    /// Opens this page of Windows Settings.
    Page(&'static str),
}

struct Tweak {
    id: &'static str,
    label: &'static str,
    help: &'static str,
    group: &'static str,
    needs: &'static str,
    how: How,
}

const fn t(id: &'static str, group: &'static str, label: &'static str, help: &'static str, needs: &'static str, how: How) -> Tweak {
    Tweak { id, label, help, group, needs, how }
}

const TWEAKS: &[Tweak] = &[
    t("extensions", EXPLORER, "Show file name extensions", "Shows endings such as .txt and .exe, so a program cannot pass itself off as a document. Folders already open may need F5.", "", How::Flag { key: ADVANCED, name: "HideFileExt", on: 0, off: 1, absent: false }),
    t("hidden_files", EXPLORER, "Show hidden files", "Protected system files stay hidden. Folders already open may need F5.", "", How::Flag { key: ADVANCED, name: "Hidden", on: 1, off: 2, absent: false }),
    t("this_pc", EXPLORER, "Open File Explorer to", "Where new windows start.", "", How::Pick { key: ADVANCED, name: "LaunchTo", choices: &[(2, "home", "Home"), (1, "this_pc", "This PC"), (3, "downloads", "Downloads")], absent: "home" }),
    t("classic_menu", EXPLORER, "Full right-click menu", "Skips the short menu and its \"Show more options\" step.", "explorer", How::Menu),
    t("end_task", TASKBAR, "End task on the right-click menu", "Adds End task to a program's taskbar button, to close one that is stuck.", "", How::Flag { key: END_TASK, name: "TaskbarEndTask", on: 1, off: 0, absent: false }),
    t("seconds", TASKBAR, "Seconds in the clock", "Uses a little more power.", "", How::Flag { key: ADVANCED, name: "ShowSecondsInSystemClock", on: 1, off: 0, absent: false }),
    t("search_box", TASKBAR, "Search", "How search looks on the taskbar.", "", How::Pick { key: SEARCH, name: "SearchboxTaskbarMode", choices: &[(0, "hidden", "Hidden"), (1, "icon", "Icon only"), (3, "label", "Icon and label"), (2, "box", "Search box")], absent: "box" }),
    t("task_view", TASKBAR, "Task View button", "Win+Tab works either way.", "", How::Flag { key: ADVANCED, name: "ShowTaskViewButton", on: 1, off: 0, absent: true }),
    t("widgets", TASKBAR, "Widgets button", "Weather and news on the taskbar.", "", How::Flag { key: ADVANCED, name: "TaskbarDa", on: 1, off: 0, absent: true }),
    t("open_taskbar", TASKBAR, "Taskbar settings", "Everything else about the taskbar, in Windows Settings.", "", How::Page("ms-settings:taskbar")),
    t("pointer_precision", GAMING, "Enhance pointer precision", "Moves the pointer further the faster you move the mouse. Turn it off for the same distance every time, as most shooters want.", "", How::Pointer),
    t("captures", GAMING, "Game clips and screenshots", "Lets Game Bar record. Off also stops recording in the background.", "", How::Flag { key: CAPTURE, name: "AppCaptureEnabled", on: 1, off: 0, absent: true }),
    t("background_recording", GAMING, "Record the last moments in the background", "Records all the time while you play, which costs some speed. Applies from the next game you start.", "", How::Flag { key: CAPTURE, name: "HistoricalCaptureEnabled", on: 1, off: 0, absent: false }),
    t("windowed_games", GAMING, "Optimisations for windowed games", "Lower delay for older games in a window or borderless. Applies from the next game you start.", "", How::DirectX("SwapEffectUpgradeEnable")),
    t("variable_refresh", GAMING, "Variable refresh rate", "Lets games that do not ask for it use a variable refresh rate. Needs a screen that has one. Applies from the next game you start.", "", How::DirectX("VRROptimizeEnable")),
    t("gpu_scheduling", GAMING, "Hardware-accelerated GPU scheduling", "Lets the graphics card manage its own memory queue.", "restart", How::Scheduling),
    t("open_graphics", GAMING, "Graphics settings", "Every app's graphics choices, in Windows Settings.", "", How::Page("ms-settings:display-advancedgraphics")),
];

/// The choices for one app's graphics card: (number Windows keeps, id, label).
const CARDS: [(&str, &str, &str); 3] = [("0", "auto", "Let Windows decide"), ("1", "saving", "Power saving"), ("2", "high", "High performance")];
const CARD_PREFIX: &str = "gpu:";

/// The parts of Windows that are not in the registry.
pub trait Live {
    /// The pointer's two thresholds and its acceleration.
    fn pointer(&self) -> Option<[i32; 3]>;
    fn set_pointer(&self, v: [i32; 3]) -> Result<(), String>;
    /// Tells File Explorer itself, which keeps its own copy of these two.
    fn folder_view(&self, id: &str, on: bool);
    /// Tells running programs that a setting changed.
    fn announce(&self);
    fn is_file(&self, path: &str) -> bool;
}

/// What was there before the first change.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
enum Was {
    Value { key: String, name: String, data: Option<Data> },
    Pointer([i32; 3]),
    /// Parts of a DirectX settings text, so later changes to its other parts survive an undo.
    Parts { name: String, parts: Vec<(String, Option<String>)> },
}

type Memory = BTreeMap<String, Was>;

/// Where the earlier values are kept.
struct Store(PathBuf);

impl Store {
    /// A file that cannot be read is an error, not an empty one: treating it as empty would
    /// lose the earlier values at the next change.
    fn load(&self) -> Result<Memory, String> {
        match std::fs::read_to_string(&self.0) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| format!("The earlier values in {} cannot be read: {e}", self.0.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Memory::new()),
            Err(e) => Err(format!("The earlier values in {} cannot be read: {e}", self.0.display())),
        }
    }
    fn save(&self, m: &Memory) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("The earlier value could not be written down, so nothing was changed: {e}");
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir).map_err(fail)?;
        }
        let part = self.0.with_extension("new");
        std::fs::write(&part, serde_json::to_string_pretty(m).map_err(|e| e.to_string())?).map_err(fail)?;
        std::fs::rename(&part, &self.0).map_err(fail)
    }
}

/// Reads "A=1;B=2;".
fn parts(text: &str) -> Vec<(String, String)> {
    text.split(';').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

fn part(text: &str, name: &str) -> Option<String> {
    parts(text).into_iter().find(|p| p.0.eq_ignore_ascii_case(name)).map(|p| p.1)
}

/// The same text with one part set, or removed for None. The other parts keep their order.
fn with_part(text: &str, name: &str, value: Option<&str>) -> String {
    let mut all = parts(text);
    match (all.iter().position(|p| p.0.eq_ignore_ascii_case(name)), value) {
        (Some(i), Some(v)) => all[i].1 = v.into(),
        (Some(i), None) => {
            all.remove(i);
        }
        (None, Some(v)) => all.push((name.into(), v.into())),
        (None, None) => {}
    }
    all.iter().map(|(k, v)| format!("{k}={v};")).collect()
}

struct Tweaks<'a> {
    reg: &'a dyn Reg,
    live: &'a dyn Live,
    store: Store,
}

impl Tweaks<'_> {
    fn directx(&self, name: &str) -> String {
        self.reg.get(Root::User, DIRECTX, name).and_then(|d| d.text().map(str::to_string)).unwrap_or_default()
    }

    fn read(&self, tweak: &Tweak) -> Value {
        if tweak.id == "widgets" && self.widgets_barred() {
            return json!(false);
        }
        match &tweak.how {
            How::Flag { key, name, on, off, absent } => match self.reg.get(Root::User, key, name) {
                None => json!(absent),
                Some(Data::Num(n)) if n == *on => json!(true),
                Some(Data::Num(n)) if n == *off => json!(false),
                Some(_) => Value::Null,
            },
            How::Pick { key, name, choices, absent } => match self.reg.get(Root::User, key, name) {
                None => json!(absent),
                Some(d) => choices.iter().find(|c| Some(c.0) == d.num()).map_or(Value::Null, |c| json!(c.1)),
            },
            How::Menu => json!(self.reg.get(Root::User, &format!(r"{MENU}\InprocServer32"), "").is_some_and(|d| d.text() == Some(""))),
            How::Pointer => self.live.pointer().map_or(Value::Null, |p| json!(p[2] != 0)),
            // Windows picks its own value when there is none, and it differs between PCs.
            How::DirectX(name) => match part(&self.directx(DIRECTX_ALL), name).as_deref() {
                Some("1") => json!(true),
                Some("0") => json!(false),
                _ => Value::Null,
            },
            How::Scheduling => match self.reg.num(Root::Machine, r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode") {
                Some(2) => json!(true),
                Some(1) => json!(false),
                _ => Value::Null,
            },
            How::Page(_) => Value::Null,
        }
    }

    fn widgets_barred(&self) -> bool {
        self.reg.num(Root::Machine, r"SOFTWARE\Policies\Microsoft\Dsh", "AllowNewsAndInterests") == Some(0)
    }

    fn locked(&self, id: &str) -> Option<String> {
        let machine = |key: &str, name: &str| self.reg.num(Root::Machine, key, name);
        let policy = || Some("A policy on this PC decides this.".to_string());
        match id {
            "widgets" if self.widgets_barred() => Some("A policy on this PC turns Widgets off.".into()),
            // Windows' own guard for this value. 4 means it is not running.
            "widgets" if machine(r"SYSTEM\CurrentControlSet\Services\UCPD", "Start").is_some_and(|s| s != 4) => Some("Windows only lets its own Settings app change this. Use Taskbar settings below.".into()),
            "search_box" if machine(r"SOFTWARE\Policies\Microsoft\Windows\Windows Search", "SearchOnTaskbarMode").is_some() => policy(),
            "captures" | "background_recording" if machine(r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR") == Some(0) => policy(),
            "gpu_scheduling" => Some("This needs an administrator and a restart. Use Graphics settings below.".into()),
            _ => None,
        }
    }

    fn default(tweak: &Tweak) -> Value {
        match &tweak.how {
            How::Flag { absent, .. } => json!(absent),
            How::Pick { absent, .. } => json!(absent),
            How::Menu => json!(false),
            How::Pointer => json!(true),
            How::DirectX(_) | How::Scheduling | How::Page(_) => Value::Null,
        }
    }

    fn board(&self) -> Vec<Control> {
        let pick = |c: &[(u32, &str, &str)]| c.iter().map(|c| Choice { value: c.1.into(), label: c.2.into() }).collect();
        let mut out: Vec<Control> = TWEAKS
            .iter()
            .map(|t| Control {
                id: t.id.into(),
                label: t.label.into(),
                help: t.help.into(),
                group: t.group.into(),
                kind: match &t.how {
                    How::Pick { choices, .. } => Kind::Choice { choices: pick(choices) },
                    How::Page(_) => Kind::Action { verb: "Open".into() },
                    _ => Kind::Toggle,
                },
                value: self.read(t),
                default: Self::default(t),
                locked: self.locked(t.id),
                confirm: false,
                needs: t.needs.into(),
            })
            .collect();
        let mut apps: Vec<String> = self.reg.values(Root::User, DIRECTX).into_iter().map(|v| v.0).filter(|n| app_name(n).is_some()).collect();
        apps.sort_by_key(|n| app_name(n).unwrap_or_default().to_lowercase());
        out.extend(apps.iter().map(|n| self.card(n)));
        out
    }

    /// One app's graphics card choice.
    fn card(&self, app: &str) -> Control {
        let now = part(&self.directx(app), "GpuPreference");
        let known = CARDS.iter().find(|c| c.0 == now.as_deref().unwrap_or("0"));
        Control {
            id: format!("{CARD_PREFIX}{app}"),
            label: app_name(app).unwrap_or_default(),
            help: app.into(),
            group: PER_APP.into(),
            kind: Kind::Choice { choices: CARDS.iter().map(|c| Choice { value: c.1.into(), label: c.2.into() }).collect() },
            // Null when Windows Settings has tied the app to one particular card.
            value: known.map_or(Value::Null, |c| json!(c.1)),
            default: json!("auto"),
            locked: None,
            confirm: false,
            needs: String::new(),
        }
    }

    /// The app a graphics card id names: one Windows already lists, or a program that exists.
    fn card_app(&self, id: &str) -> Result<Option<String>, String> {
        let Some(app) = id.strip_prefix(CARD_PREFIX) else { return Ok(None) };
        let app = app.replace('/', "\\");
        if let Some((known, _)) = self.reg.values(Root::User, DIRECTX).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(&app)) {
            return if app_name(&known).is_some() { Ok(Some(known)) } else { Err("That is not an app.".into()) };
        }
        let drive = app.len() > 3 && app.as_bytes()[0].is_ascii_alphabetic() && &app.as_bytes()[1..3] == b":\\";
        let plain = app.chars().count() <= 1024 && !app.chars().any(|c| c.is_control() || "<>\"|?*;".contains(c)) && !app[2.min(app.len())..].contains(':') && !app.split('\\').any(|p| p == ".." || p == ".");
        if !(drive && plain && app.to_ascii_lowercase().ends_with(".exe") && self.live.is_file(&app)) {
            return Err("Choose a program file, one that ends in .exe.".into());
        }
        Ok(Some(app))
    }

    fn set(&self, id: &str, value: &Value) -> Result<(), String> {
        if let Some(app) = self.card_app(id)? {
            let card = CARDS.iter().find(|c| Some(c.1) == value.as_str()).ok_or("That is not one of the choices.")?;
            // Windows Settings names a particular card in a second part, which would win.
            let want = [("SpecificAdapter", None), ("GpuPreference", (card.1 != "auto").then_some(card.0))];
            return self.change(&format!("{CARD_PREFIX}{app}"), || self.parts_now(&app, &["SpecificAdapter", "GpuPreference"]), || self.write_parts(&app, &want));
        }
        let tweak = TWEAKS.iter().find(|t| t.id == id).ok_or_else(|| format!("unknown setting: {id}"))?;
        if let Some(why) = self.locked(id) {
            return Err(why);
        }
        let on = || value.as_bool().ok_or("This setting is either on or off.".to_string());
        let number = |key: &'static str, name: &'static str, n: u32| self.change(id, || self.value_now(key, name), || self.reg.set(key, name, &Data::Num(n)));
        match &tweak.how {
            How::Flag { key, name, on: yes, off: no, .. } => {
                let on = on()?;
                number(key, name, if on { *yes } else { *no })?;
                self.live.folder_view(id, on);
            }
            How::Pick { key, name, choices, .. } => {
                let choice = choices.iter().find(|c| Some(c.1) == value.as_str()).ok_or("That is not one of the choices.")?;
                number(key, name, choice.0)?;
            }
            How::Menu => {
                let (on, key) = (on()?, format!(r"{MENU}\InprocServer32"));
                self.change(id, || self.value_now(&key, ""), || if on { self.reg.set(&key, "", &Data::Text(String::new())) } else { self.drop_menu() })?;
            }
            How::Pointer => {
                let on = on()?;
                let now = || self.live.pointer().map(Was::Pointer).ok_or("Windows did not say how the pointer is set.".to_string());
                self.change(id, now, || self.live.set_pointer(if on { [6, 10, 1] } else { [0, 0, 0] }))?;
            }
            How::DirectX(name) => {
                let on = on()?;
                self.change(id, || self.parts_now(DIRECTX_ALL, &[name]), || self.write_parts(DIRECTX_ALL, &[(name, Some(if on { "1" } else { "0" }))]))?;
            }
            How::Scheduling | How::Page(_) => return Err("This cannot be changed here.".into()),
        }
        if self.read(tweak) != *value {
            return Err("Windows did not keep the change.".into());
        }
        self.live.announce();
        Ok(())
    }

    /// Writes down what is there now, once, then makes the change. If the change fails, what
    /// was only just written down is dropped again.
    fn change(&self, id: &str, now: impl FnOnce() -> Result<Was, String>, make: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        let mut memory = self.store.load()?;
        let first = !memory.contains_key(id);
        // Asked every time, because it refuses a value that must not be written over.
        let was = now()?;
        if first {
            memory.insert(id.into(), was);
            self.store.save(&memory)?;
        }
        make().inspect_err(|_| {
            if first {
                memory.remove(id);
                let _ = self.store.save(&memory);
            }
        })
    }

    /// Refuses what it could not put back.
    fn value_now(&self, key: &str, name: &str) -> Result<Was, String> {
        match self.reg.get(Root::User, key, name) {
            Some(Data::Other) => Err(UNKNOWN.into()),
            data => Ok(Was::Value { key: key.into(), name: name.into(), data }),
        }
    }

    /// Refuses text it would not write back the same way.
    fn parts_now(&self, name: &str, of: &[&str]) -> Result<Was, String> {
        if self.reg.get(Root::User, DIRECTX, name).is_some_and(|d| d.text().is_none()) {
            return Err(UNKNOWN.into());
        }
        let text = self.directx(name);
        Ok(Was::Parts { name: name.into(), parts: of.iter().map(|p| (p.to_string(), part(&text, p))).collect() })
    }

    fn write_parts(&self, name: &str, want: &[(&str, Option<&str>)]) -> Result<(), String> {
        let text = want.iter().fold(self.directx(name), |t, (k, v)| with_part(&t, k, *v));
        if text.is_empty() {
            self.reg.remove(DIRECTX, name)
        } else {
            self.reg.set(DIRECTX, name, &Data::Text(text))
        }
    }

    fn drop_menu(&self) -> Result<(), String> {
        let key = format!(r"{MENU}\InprocServer32");
        self.reg.remove(&key, "")?;
        self.reg.remove_empty_key(&key)?;
        self.reg.remove_empty_key(MENU)
    }

    fn undo(&self, id: &str) -> Result<(), String> {
        let mut memory = self.store.load()?;
        let was = memory.get(id).cloned().ok_or("Ace Rig has not changed this.")?;
        match &was {
            Was::Value { key, name, data: Some(d) } => self.reg.set(key, name, d)?,
            Was::Value { data: None, .. } if id == "classic_menu" => self.drop_menu()?,
            Was::Value { key, name, data: None } => self.reg.remove(key, name)?,
            Was::Pointer(p) => self.live.set_pointer(*p)?,
            Was::Parts { name, parts } => self.write_parts(name, &parts.iter().map(|(k, v)| (k.as_str(), v.as_deref())).collect::<Vec<_>>())?,
        }
        if let Some(on) = TWEAKS.iter().find(|t| t.id == id).and_then(|t| self.read(t).as_bool()) {
            self.live.folder_view(id, on);
            // Telling Explorer writes the value too, so take it out again if there was none.
            if let Was::Value { key, name, data: None } = &was {
                self.reg.remove(key, name)?;
            }
        }
        memory.remove(id);
        self.store.save(&memory)?;
        self.live.announce();
        Ok(())
    }
}

/// What to call an entry of the per-app list: the program's file name, or a Store app's name.
/// None for the entries that are not apps.
fn app_name(entry: &str) -> Option<String> {
    if entry.contains('\\') && entry.to_ascii_lowercase().ends_with(".exe") {
        return Path::new(entry.rsplit('\\').next()?).file_stem().map(|s| s.to_string_lossy().into_owned());
    }
    let (package, _) = entry.split_once('!')?;
    let name = package.split('_').next()?;
    Some(name.split_once('.').map_or(name, |n| n.1).to_string())
}

/// The page of Windows Settings an id opens, if it is one that does.
fn page(id: &str) -> Option<&'static str> {
    TWEAKS.iter().find(|t| t.id == id).and_then(|t| match t.how {
        How::Page(uri) => Some(uri),
        _ => None,
    })
}

/// One change at a time, so two windows cannot both write down an earlier value.
static ONE: Mutex<()> = Mutex::new(());

fn run<T>(f: impl FnOnce(&Tweaks) -> Result<T, String>) -> Result<T, String> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    os::with(Store(crate::data_dir().join("tweaks.json")), f)
}

async fn off_thread<T: Send + 'static>(f: impl FnOnce(&Tweaks) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || run(f)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn tweaks_board() -> Result<Vec<Control>, String> {
    off_thread(|t| Ok(t.board())).await
}

/// Answers with the fresh board, so the page shows what Windows now has.
#[tauri::command]
pub async fn tweaks_set(id: String, value: Value) -> Result<Vec<Control>, String> {
    if let Some(uri) = page(&id) {
        std::process::Command::new("explorer.exe").arg(uri).spawn().map_err(|e| format!("could not open Windows Settings: {e}"))?;
        return tweaks_board().await;
    }
    off_thread(move |t| t.set(&id, &value).map(|_| t.board())).await
}

#[tauri::command]
pub async fn tweaks_undo(id: String) -> Result<Vec<Control>, String> {
    off_thread(move |t| t.undo(&id).map(|_| t.board())).await
}

/// The ids `tweaks_undo` can put back.
#[tauri::command]
pub async fn tweaks_changed() -> Result<Vec<String>, String> {
    off_thread(|t| Ok(t.store.load()?.into_keys().collect())).await
}

#[cfg(windows)]
mod os {
    use super::*;
    use windows_sys::Win32::Foundation::LPARAM;
    use windows_sys::Win32::UI::Shell::{SHGetSetSettings, SHELLSTATEA, SSF_SHOWALLOBJECTS, SSF_SHOWEXTENSIONS};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SystemParametersInfoW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_GETMOUSE, SPI_SETMOUSE, WM_SETTINGCHANGE};

    pub struct Desktop;

    impl Live for Desktop {
        fn pointer(&self) -> Option<[i32; 3]> {
            let mut p = [0i32; 3];
            (unsafe { SystemParametersInfoW(SPI_GETMOUSE, 0, p.as_mut_ptr().cast(), 0) } != 0).then_some(p)
        }
        fn set_pointer(&self, mut v: [i32; 3]) -> Result<(), String> {
            if unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, v.as_mut_ptr().cast(), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) } == 0 {
                return Err(format!("Windows did not change the pointer: {}", std::io::Error::last_os_error()));
            }
            Ok(())
        }
        fn folder_view(&self, id: &str, on: bool) {
            // The first two bits are "show all" and "show extensions".
            let (mask, bit) = match id {
                "hidden_files" => (SSF_SHOWALLOBJECTS, 1),
                "extensions" => (SSF_SHOWEXTENSIONS, 2),
                _ => return,
            };
            let mut s: SHELLSTATEA = unsafe { std::mem::zeroed() };
            s._bitfield1 = if on { bit } else { 0 };
            unsafe { SHGetSetSettings(&mut s, mask, 1) };
        }
        fn announce(&self) {
            let what: Vec<u16> = "TraySettings".encode_utf16().chain(Some(0)).collect();
            unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, what.as_ptr() as LPARAM, SMTO_ABORTIFHUNG, 200, std::ptr::null_mut()) };
        }
        fn is_file(&self, path: &str) -> bool {
            Path::new(path).is_file()
        }
    }

    pub fn with<T>(store: Store, f: impl FnOnce(&Tweaks) -> Result<T, String>) -> Result<T, String> {
        f(&Tweaks { reg: &crate::reg::Windows, live: &Desktop, store })
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;
    pub fn with<T>(_store: Store, _f: impl FnOnce(&Tweaks) -> Result<T, String>) -> Result<T, String> {
        Err("These settings are only available on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reg::fake::Fake;
    use std::cell::{Cell, RefCell};
    use std::collections::HashSet;

    struct Pretend {
        pointer: Cell<[i32; 3]>,
        told: RefCell<Vec<(String, bool)>>,
    }
    impl Live for Pretend {
        fn pointer(&self) -> Option<[i32; 3]> {
            Some(self.pointer.get())
        }
        fn set_pointer(&self, v: [i32; 3]) -> Result<(), String> {
            self.pointer.set(v);
            Ok(())
        }
        fn folder_view(&self, id: &str, on: bool) {
            self.told.borrow_mut().push((id.into(), on));
        }
        fn announce(&self) {}
        fn is_file(&self, path: &str) -> bool {
            path == r"D:\Games\New Game\game.exe"
        }
    }

    fn check(reg: Fake, f: impl FnOnce(&Tweaks, &Fake, &Pretend)) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let file = std::env::temp_dir().join(format!("acerig-tweaks-{}-{n}.json", std::process::id()));
        let live = Pretend { pointer: Cell::new([5, 9, 1]), told: RefCell::default() };
        f(&Tweaks { reg: &reg, live: &live, store: Store(file.clone()) }, &reg, &live);
        let _ = std::fs::remove_file(file);
    }

    fn value(t: &Tweaks, id: &str) -> Value {
        t.board().into_iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{id}")).value
    }

    #[test]
    fn ids_are_unique_and_every_control_is_whole() {
        check(Fake::default(), |t, _, _| {
            let b = t.board();
            assert_eq!(b.iter().map(|c| &c.id).collect::<HashSet<_>>().len(), b.len());
            assert!(b.iter().all(|c| !c.label.is_empty() && !c.help.is_empty() && ["", "signout", "explorer", "restart"].contains(&c.needs.as_str())));
        });
        assert!(TWEAKS.iter().all(|t| page(t.id).is_none_or(|p| p.starts_with("ms-settings:"))));
        assert_eq!(page("widgets"), None);
    }

    #[test]
    fn every_setting_goes_there_and_back() {
        let reg = Fake::default();
        reg.put(Root::User, ADVANCED, "HideFileExt", Data::Num(1));
        reg.put(Root::User, SEARCH, "SearchboxTaskbarMode", Data::Num(0));
        reg.put(Root::User, DIRECTX, DIRECTX_ALL, Data::Text("AutoHDREnable=0;SwapEffectUpgradeEnable=1;".into()));
        check(reg, |t, reg, live| {
            let before: Vec<_> = reg.all();
            let mut n = 0;
            for c in t.board().into_iter().filter(|c| c.locked.is_none() && !matches!(c.kind, Kind::Action { .. })) {
                let others: Vec<Value> = match &c.kind {
                    Kind::Choice { choices } => choices.iter().map(|x| json!(x.value)).collect(),
                    _ => vec![json!(true), json!(false)],
                };
                for v in &others {
                    t.set(&c.id, v).unwrap();
                    assert_eq!(value(t, &c.id), *v, "{}", c.id);
                }
                t.undo(&c.id).unwrap();
                assert_eq!(value(t, &c.id), c.value, "{}", c.id);
                assert!(t.undo(&c.id).is_err(), "nothing left to undo for {}", c.id);
                n += 1;
            }
            assert_eq!(n, 14);
            assert_eq!(reg.all(), before);
            assert_eq!(live.pointer.get(), [5, 9, 1], "the exact thresholds come back");
            assert!(!reg.has_key(Root::User, MENU));
            assert_eq!(live.told.borrow().iter().filter(|t| t.0 == "extensions").count(), 3);
        });
    }

    #[test]
    fn the_first_value_is_the_one_kept() {
        let reg = Fake::default();
        reg.put(Root::User, ADVANCED, "LaunchTo", Data::Num(3));
        check(reg, |t, reg, _| {
            t.set("this_pc", &json!("home")).unwrap();
            t.set("this_pc", &json!("this_pc")).unwrap();
            t.undo("this_pc").unwrap();
            assert_eq!(reg.num(Root::User, ADVANCED, "LaunchTo"), Some(3));
        });
    }

    #[test]
    fn a_refused_write_is_reported_and_leaves_nothing_to_undo() {
        check(Fake { refuse: Some("Hidden"), ..Default::default() }, |t, _, _| {
            assert!(t.set("hidden_files", &json!(true)).is_err());
            assert!(t.store.load().unwrap().is_empty());
        });
    }

    #[test]
    fn wrong_values_and_names_are_refused() {
        check(Fake::default(), |t, reg, _| {
            for (id, v) in [("extensions", json!(1)), ("extensions", json!("true")), ("this_pc", json!("cmd")), ("search_box", json!(0)), ("nope", json!(true)), ("gpu_scheduling", json!(true)), ("open_taskbar", Value::Null), ("pointer_precision", Value::Null)] {
                assert!(t.set(id, &v).is_err(), "{id} {v}");
            }
            assert!(reg.all().is_empty());
            assert!(t.store.load().unwrap().is_empty());
        });
    }

    #[test]
    fn a_value_we_could_not_put_back_is_left_alone() {
        let reg = Fake::default();
        reg.put(Root::User, ADVANCED, "HideFileExt", Data::Other);
        reg.put(Root::User, ADVANCED, "LaunchTo", Data::Other);
        reg.put(Root::User, &format!(r"{MENU}\InprocServer32"), "", Data::Other);
        reg.put(Root::User, DIRECTX, DIRECTX_ALL, Data::Other);
        reg.put(Root::User, DIRECTX, r"C:\a.exe", Data::Other);
        check(reg, |t, reg, _| {
            let before = reg.all();
            for (id, v) in [("extensions", json!(true)), ("this_pc", json!("home")), ("classic_menu", json!(true)), ("windowed_games", json!(true)), (r"gpu:C:\a.exe", json!("high"))] {
                assert_eq!(t.set(id, &v), Err(UNKNOWN.into()), "{id}");
            }
            assert_eq!(value(t, "extensions"), Value::Null);
            assert_eq!(reg.all(), before);
            assert!(t.store.load().unwrap().is_empty());
        });
    }

    #[test]
    fn unreadable_memory_stops_changes() {
        check(Fake::default(), |t, reg, _| {
            std::fs::write(&t.store.0, "not json").unwrap();
            assert!(t.set("seconds", &json!(true)).is_err());
            assert!(reg.all().is_empty());
        });
    }

    #[test]
    fn locks_follow_the_pc() {
        let reg = Fake::default();
        reg.put(Root::Machine, r"SYSTEM\CurrentControlSet\Services\UCPD", "Start", Data::Num(1));
        reg.put(Root::Machine, r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR", Data::Num(0));
        check(reg, |t, _, _| {
            assert!(t.locked("widgets").unwrap().contains("Settings"));
            assert!(t.set("widgets", &json!(false)).is_err() && t.set("captures", &json!(false)).is_err());
            assert_eq!(t.locked("seconds"), None);
        });
    }

    #[test]
    fn a_card_for_one_app() {
        let old = r"C:\Steam\bf6.exe";
        let reg = Fake::default();
        reg.put(Root::User, DIRECTX, old, Data::Text("AppStatus=4;SpecificAdapter=1&2;GpuPreference=1073741824;AutoHDREnable=2097;".into()));
        reg.put(Root::User, DIRECTX, "GraphicsFeaturesNotificationConfig", Data::Num(1));
        reg.put(Root::User, DIRECTX, "Atari.TotalChaos_xka83p2csqhz2!Game", Data::Text("AppStatus=1;".into()));
        check(reg, |t, reg, _| {
            let names: Vec<String> = t.board().into_iter().filter(|c| c.group == PER_APP).map(|c| c.label).collect();
            assert_eq!(names, ["bf6", "TotalChaos"]);
            let id = format!("gpu:{old}");
            assert_eq!(value(t, &id), Value::Null);
            t.set(&id.to_uppercase().replace("GPU:", "gpu:"), &json!("high")).unwrap();
            assert_eq!(reg.get(Root::User, DIRECTX, old), Some(Data::Text("AppStatus=4;GpuPreference=2;AutoHDREnable=2097;".into())));
            t.undo(&id).unwrap();
            let back = t.directx(old);
            assert_eq!((part(&back, "GpuPreference").as_deref(), part(&back, "SpecificAdapter").as_deref(), part(&back, "AppStatus").as_deref()), (Some("1073741824"), Some("1&2"), Some("4")));

            let new = r"gpu:D:\Games\New Game\game.exe";
            t.set(new, &json!("saving")).unwrap();
            assert_eq!(value(t, new), json!("saving"));
            t.undo(new).unwrap();
            assert!(reg.get(Root::User, DIRECTX, &new[4..]).is_none());
            for bad in ["gpu:", "gpu:game.exe", r"gpu:D:\no.exe", r"gpu:D:\Games\..\Games\New Game\game.exe", r"gpu:\\pc\share\a.exe", "gpu:DirectXUserGlobalSettings", "gpu:GraphicsFeaturesNotificationConfig", "gpu:é", "gpu:D:\\a;b.exe"] {
                assert!(t.set(bad, &json!("high")).is_err(), "{bad}");
            }
            assert!(t.set(&id, &json!("9")).is_err());
        });
    }

    #[test]
    fn directx_parts() {
        assert_eq!(with_part("A=0;B=1;", "B", Some("0")), "A=0;B=0;");
        assert_eq!(with_part("A=0;", "B", Some("1")), "A=0;B=1;");
        assert_eq!(with_part("", "B", Some("1")), "B=1;");
        assert_eq!(with_part("A=0;B=1;", "a", None), "B=1;");
    }

    /// Reads this PC's real settings. Changes nothing.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn read_this_pc() {
        let board = os::with(Store(std::env::temp_dir().join("acerig-tweaks-none.json")), |t| Ok(t.board())).unwrap();
        for c in board {
            println!("{} = {} locked {:?}", c.id, c.value, c.locked);
        }
    }
}
