//! Keys of your own for the dashboard: each opens something (a program, a file, a folder, a
//! link), presses a keyboard shortcut for whatever window has the keyboard, or has Ace Rig do
//! something of its own. They are set up on the Dashboard page of the main window, or one at a
//! time on the dashboard itself, and kept with the settings. A press only ever says which key
//! it was, so nothing a page shows can make up a command.

use crate::{dash, AppState, Settings};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Key {
    pub id: String,
    pub name: String,
    /// "open", "link", "keys", "rig" or "obs".
    pub does: String,
    /// What to open, the web address, the shortcut as in `Ctrl+Shift+Esc`, or what Ace Rig does:
    /// see `rig_can`. For OBS it is as `obs::parse` reads it. Empty for a key that is not set up yet.
    pub what: String,
    /// One of `ICONS`, or empty.
    #[serde(default)]
    pub icon: String,
    /// The key's face, as in `#2f6fb5`, or empty for the theme's.
    #[serde(default)]
    pub colour: String,
    /// What the program of an "open" key is started with, each one whole. No shell reads them.
    #[serde(default)]
    pub args: Vec<String>,
    /// Made on the dashboard for one tile of its own. It goes when no tile names it any more.
    #[serde(default)]
    pub single: bool,
}

/// The most keys that are not `single`, and the most that are.
pub const MOST: usize = 48;
pub const MOST_SINGLE: usize = 160;
const MOST_ARGS: usize = 8;
const LONGEST_ARG: usize = 200;

/// The icons a key can have. `DASH_KEY_ICONS` in ui/dashkinds.js draws them.
pub const ICONS: [&str; 28] = [
    "play", "pause", "stop", "music", "speaker", "mic", "game", "film", "camera", "chat", "mail", "phone", "globe", "folder", "pen", "keyboard", "gear", "home", "lock", "power", "bolt", "sun", "moon", "cloud", "clock", "flag", "star", "heart",
];

const SHIFT: u16 = 0x10;
const CTRL: u16 = 0x11;
const ALT: u16 = 0x12;
const WIN: u16 = 0x5B;

/// The keys of a shortcut in the order they go down: the ones to hold, then at most one other.
pub fn shortcut(text: &str) -> Result<Vec<u16>, String> {
    let mut out: Vec<u16> = Vec::new();
    let mut last = false;
    for part in text.split('+').map(|p| p.trim().to_lowercase()) {
        if last {
            return Err("A shortcut is keys to hold and then one more, as in Ctrl+Shift+Esc.".into());
        }
        let held = match part.as_str() {
            "ctrl" | "control" => Some(CTRL),
            "shift" => Some(SHIFT),
            "alt" => Some(ALT),
            "win" | "windows" => Some(WIN),
            _ => None,
        };
        let vk = match held {
            Some(v) => v,
            None => {
                last = true;
                named(&part).ok_or_else(|| if part.is_empty() { "A key is missing from the shortcut.".to_string() } else { format!("\"{part}\" is not a key this knows.") })?
            }
        };
        if out.contains(&vk) {
            return Err("A key is in the shortcut twice.".into());
        }
        out.push(vk);
    }
    Ok(out)
}

fn named(key: &str) -> Option<u16> {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase() as u16);
        }
    }
    if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then_some(0x6F + n);
    }
    Some(match key {
        "enter" | "return" => 0x0D,
        "esc" | "escape" => 0x1B,
        "tab" => 0x09,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "insert" | "ins" => 0x2D,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "pgup" => 0x21,
        "pagedown" | "pgdn" => 0x22,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "printscreen" | "prtsc" => 0x2C,
        "playpause" | "play" => 0xB3,
        "next" => 0xB0,
        "previous" | "prev" => 0xB1,
        "stop" => 0xB2,
        "volumeup" => 0xAF,
        "volumedown" => 0xAE,
        "mute" => 0xAD,
        _ => return None,
    })
}

/// The keys that Windows wants marked as not being on the number pad.
fn extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B | 0xAD..=0xB3)
}

/// Whether this is something Ace Rig does from a key. Nothing that is hard to undo is here and
/// nothing of the kind may be added: no signing out, no sleep, no restart, no shutting down.
fn rig_can(what: &str) -> bool {
    let id = |t: &str| !t.is_empty() && t.len() <= 64 && t.chars().all(|c| c.is_ascii_alphanumeric() || "-_{}".contains(c));
    match what.split_once(':') {
        None => ["mute", "lock"].contains(&what),
        Some(("power", mode)) => crate::power::MODES.iter().any(|m| m.0 == mode),
        Some(("mode" | "plan", which)) => id(which),
        _ => false,
    }
}

fn web_address(what: &str) -> bool {
    let rest = what.strip_prefix("https://").or_else(|| what.strip_prefix("http://"));
    rest.is_some_and(|r| !r.is_empty() && !r.chars().any(|c| c.is_whitespace() || c.is_control()))
}

/// Puts the face of a key and what it does in order, or says what is wrong with it. An icon or
/// a colour that is none only costs the key that, unless `strict`.
fn settle(k: &mut Key, strict: bool) -> Result<(), String> {
    if !k.icon.is_empty() && !ICONS.contains(&k.icon.as_str()) {
        if strict {
            return Err("There is no such icon.".into());
        }
        k.icon.clear();
    }
    k.colour = k.colour.trim().to_ascii_lowercase();
    if !k.colour.is_empty() && !k.colour.strip_prefix('#').is_some_and(|c| c.len() == 6 && c.chars().all(|d| d.is_ascii_hexdigit())) {
        if strict {
            return Err("A colour is written as in #2f6fb5.".into());
        }
        k.colour.clear();
    }
    if k.does != "open" {
        k.args.clear();
    }
    k.args = k.args.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
    // Without one of its arguments a program may do something else, so the key is not kept with
    // only some of them.
    if k.args.len() > MOST_ARGS {
        return Err(format!("A program gets {MOST_ARGS} arguments at most."));
    }
    if k.args.iter().any(|a| a.chars().count() > LONGEST_ARG || a.chars().any(char::is_control)) {
        return Err(format!("An argument is one line of {LONGEST_ARG} characters at most."));
    }
    match k.does.as_str() {
        _ if k.what.is_empty() => Ok(()),
        "keys" => shortcut(&k.what).map(|_| ()),
        "link" if !web_address(&k.what) => Err("A web address starts with http:// or https:// and has no spaces in it.".into()),
        "rig" if !rig_can(&k.what) => Err("That is not something Ace Rig does from a key.".into()),
        "obs" => crate::obs::parse(&k.what).map(|_| ()),
        _ => Ok(()),
    }
}

/// What is kept of a list of keys, in its order: at most `MOST` and `MOST_SINGLE`, each with an
/// id of its own, a short name and one of the things a key does. What is wrong with a key is an
/// error when `strict`, and otherwise that key is dropped.
pub fn tidy(keys: Vec<Key>, strict: bool) -> Result<Vec<Key>, String> {
    let mut out: Vec<Key> = Vec::new();
    for mut k in keys {
        if out.iter().filter(|o| o.single == k.single).count() >= if k.single { MOST_SINGLE } else { MOST } {
            if strict {
                return Err(if k.single { format!("The dashboard has room for {MOST_SINGLE} keys made on it.") } else { format!("The dashboard keeps {MOST} keys at most.") });
            }
            continue;
        }
        k.name = k.name.trim().chars().take(24).collect();
        k.what = k.what.trim().to_string();
        let fine = !k.id.is_empty() && k.id.len() <= 16 && k.id.chars().all(|c| c.is_ascii_alphanumeric()) && !out.iter().any(|o| o.id == k.id) && ["open", "link", "keys", "rig", "obs"].contains(&k.does.as_str()) && k.what.chars().count() <= 400 && !k.what.contains(['\0', '\r', '\n']);
        match (fine, settle(&mut k, strict)) {
            (true, Ok(())) => out.push(k),
            (true, Err(e)) if strict => return Err(format!("{}: {e}", if k.name.is_empty() { "A key" } else { &k.name })),
            (false, _) if strict => return Err("That is not a key the dashboard can keep.".into()),
            _ => {}
        }
    }
    Ok(out)
}

/// The keys without the ones made for a single tile that no tile names any more.
pub fn without_unused(mut keys: Vec<Key>, named: &[String]) -> Vec<Key> {
    keys.retain(|k| !k.single || named.contains(&k.id));
    keys
}

/// For the settings file: a list that is wrong in part keeps the rest.
pub fn lenient<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Key>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let keys = v.as_array().map(|a| a.iter().filter_map(|k| serde_json::from_value(k.clone()).ok()).collect()).unwrap_or_default();
    Ok(tidy(keys, false).unwrap_or_default())
}

/// Text without the one pair of quotes that Windows puts around a copied path.
fn unquoted(what: &str) -> &str {
    let what = what.trim();
    what.strip_prefix('"').and_then(|w| w.strip_suffix('"')).unwrap_or(what).trim()
}

/// Whether this is a file that only cmd.exe can run. Windows passes over dots and spaces at the
/// end of a name.
fn batch(path: &str) -> bool {
    let path = path.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    path.ends_with(".bat") || path.ends_with(".cmd")
}

const NO_PROGRAM: &str = "Windows cannot find that program.";

/// The program that is meant. One named without its folder is looked for as the Run box does:
/// first `on_path`, then among the `App Paths` that programs leave in the registry, by the name
/// of its .exe file.
fn program(what: &str, on_path: impl Fn(&str) -> Option<String>, app_path: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    const BATCH: &str = "A batch file cannot be given arguments from a key.";
    let what = unquoted(what);
    if batch(what) {
        return Err(BATCH.into());
    }
    let full = if what.is_empty() {
        None
    } else if what.contains(['\\', '/', ':']) {
        Some(what.to_string())
    } else {
        let exe = if what.to_ascii_lowercase().ends_with(".exe") { what.to_string() } else { format!("{what}.exe") };
        on_path(what).or_else(|| app_path(&exe))
    };
    let full = full.ok_or(NO_PROGRAM)?;
    if batch(&full) {
        return Err(BATCH.into());
    }
    Ok(full)
}

/// Where a program says it is, in the user's part of the registry or else the PC's. Only read.
#[cfg_attr(not(windows), allow(dead_code))]
fn app_path(r: &dyn crate::reg::Reg, exe: &str) -> Option<String> {
    let key = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
    [crate::reg::Root::User, crate::reg::Root::Machine].into_iter().find_map(|root| {
        let path = crate::startup::expand(r.get(root, &key, "")?.text()?, |n| std::env::var(n).ok());
        Some(unquoted(&path).to_string()).filter(|p| !p.is_empty())
    })
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Storage::FileSystem::SearchPathW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn open(what: &str) -> Result<(), String> {
        let code = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(what).as_ptr(), null(), null(), SW_SHOWNORMAL) } as usize;
        if code > 32 {
            Ok(())
        } else {
            Err(match code {
                2 | 3 => "Windows cannot find that.".to_string(),
                5 => "Windows may not open that.".to_string(),
                31 => "No program is set to open that.".to_string(),
                _ => format!("Windows did not open that ({code})."),
            })
        }
    }

    /// The file Windows finds for a name in its own folders and on the PATH.
    fn on_path(name: &str) -> Option<String> {
        let (name, exe) = (wide(name), wide(".exe"));
        let mut buf = vec![0u16; 1024];
        let find = |buf: &mut [u16]| unsafe { SearchPathW(null(), name.as_ptr(), exe.as_ptr(), buf.len() as u32, buf.as_mut_ptr(), null_mut()) } as usize;
        let mut n = find(&mut buf);
        if n > buf.len() {
            buf = vec![0; n];
            n = find(&mut buf);
        }
        let found = String::from_utf16(buf.get(..n).filter(|b| !b.is_empty())?).ok()?;
        (!std::path::Path::new(&found).is_dir()).then_some(found)
    }

    /// Starts a program with arguments, each handed over as it is and never through a shell. It
    /// is not waited for.
    pub fn launch(what: &str, args: &[String]) -> Result<(), String> {
        let program = program(what, on_path, |exe| app_path(&crate::reg::Windows, exe))?;
        let mut c = std::process::Command::new(&program);
        c.args(args);
        if let Some(folder) = std::path::Path::new(&program).parent().filter(|f| !f.as_os_str().is_empty()) {
            c.current_dir(folder);
        }
        c.spawn().map(|_| ()).map_err(|e| match (e.kind(), e.raw_os_error()) {
            // 267 is a folder that is not there.
            (std::io::ErrorKind::NotFound, _) | (_, Some(267)) => NO_PROGRAM.to_string(),
            (_, Some(740)) => "That program asks for administrator rights, and a key with arguments cannot give it those.".to_string(),
            (std::io::ErrorKind::PermissionDenied, _) => "Windows may not open that.".to_string(),
            (_, Some(193)) => "That is not a program, and only a program takes arguments.".to_string(),
            _ => format!("Windows did not start that: {e}"),
        })
    }

    pub fn press(keys: &[u16]) -> Result<(), String> {
        // Held with another key it would be a different shortcut.
        if [SHIFT, CTRL, ALT, WIN, 0x5C].iter().any(|k| (unsafe { GetAsyncKeyState(*k as i32) }) < 0) {
            return Err("Let go of the keyboard first.".into());
        }
        let one = |vk: u16, up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 } | if extended(vk) { KEYEVENTF_EXTENDEDKEY } else { 0 }, time: 0, dwExtraInfo: 0 } } };
        let ups: Vec<INPUT> = keys.iter().rev().map(|k| one(*k, true)).collect();
        let all: Vec<INPUT> = keys.iter().map(|k| one(*k, false)).chain(ups.iter().copied()).collect();
        let size = std::mem::size_of::<INPUT>() as i32;
        if unsafe { SendInput(all.len() as u32, all.as_ptr(), size) } as usize == all.len() {
            return Ok(());
        }
        // No key must stay down.
        unsafe { SendInput(ups.len() as u32, ups.as_ptr(), size) };
        Err("Windows did not take the shortcut.".into())
    }
}

#[cfg(not(windows))]
mod os {
    pub fn open(_what: &str) -> Result<(), String> {
        Err("Only on Windows.".into())
    }
    pub fn launch(_program: &str, _args: &[String]) -> Result<(), String> {
        Err("Only on Windows.".into())
    }
    pub fn press(_keys: &[u16]) -> Result<(), String> {
        Err("Only on Windows.".into())
    }
}

/// Presses a shortcut for whatever window has the keyboard.
pub fn press(text: &str) -> Result<(), String> {
    os::press(&shortcut(text)?)
}

/// Opens a program, a file, a folder or a link, as Windows would from its Run box.
pub(crate) fn open(what: &str) -> Result<(), String> {
    os::open(what)
}

/// Starts a program in its own folder and does not wait for it.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn launch(what: &str, args: &[String]) -> Result<(), String> {
    os::launch(what, args)
}

fn saved(app: &AppHandle) -> Vec<Key> {
    app.state::<AppState>().settings.lock().unwrap().deck.clone()
}

/// Changes the keys and keeps them, all under one lock, so that a change made elsewhere at the
/// same moment is not lost. Nothing changes if `change` fails or it cannot be written. Whoever
/// shows the keys hears them as the event "deck", and pages that changed with them as "dash".
fn keep(app: &AppHandle, change: impl FnOnce(&mut Settings) -> Result<(), String>) -> Result<Vec<Key>, String> {
    let (keys, pages) = {
        let st = app.state::<AppState>();
        let mut s = st.settings.lock().unwrap();
        let mut next = s.clone();
        change(&mut next)?;
        crate::store_settings(&next)?;
        let before = std::mem::replace(&mut *s, next);
        (s.deck.clone(), (s.dashboard.pages != before.dashboard.pages).then(|| s.dashboard.pages.clone()))
    };
    // The key first, so that it is known when a tile names it.
    let _ = app.emit("deck", &keys);
    if let Some(pages) = pages {
        let _ = app.emit("dash", &pages);
    }
    Ok(keys)
}
#[tauri::command]
pub fn deck_state(app: AppHandle) -> Vec<Key> {
    saved(&app)
}

/// The keys that are not a tile's own, all of them, from the Dashboard page of the main window
/// and from nowhere else. The keys made on the dashboard stay as they are: see `merged`.
#[tauri::command(async)]
pub fn deck_set(app: AppHandle, window: WebviewWindow, keys: Vec<Key>) -> Result<Vec<Key>, String> {
    crate::only_main(&window)?;
    keep(&app, |s| {
        s.deck = tidy(merged(std::mem::take(&mut s.deck), keys)?, true)?;
        Ok(())
    })
}

/// The main window's keys, and after them the ones made on the dashboard just as they were. The
/// main window may not have heard of those yet, so what it says of them, or leaves out, counts
/// for nothing.
fn merged(had: Vec<Key>, sent: Vec<Key>) -> Result<Vec<Key>, String> {
    let singles: Vec<Key> = had.into_iter().filter(|k| k.single).collect();
    let mut keys: Vec<Key> = sent.into_iter().filter(|k| !k.single).collect();
    if keys.iter().any(|k| singles.iter().any(|s| s.id == k.id)) {
        return Err("That key was made on the dashboard and can only be changed there.".into());
    }
    keys.extend(singles);
    Ok(keys)
}

/// A key set up on the dashboard itself: one key, or a new one when its id is empty. Only the
/// dashboard's own window writes this way, and only ever one key at a time. A new key is given
/// to the key tile `tile` in the same write, so it is never there without a tile that names it.
/// Tiles of two pages may have the same id: `page` says which page, counted from 0.
#[tauri::command(async)]
pub fn deck_write(app: AppHandle, window: WebviewWindow, key: Key, tile: Option<String>, page: Option<usize>) -> Result<Vec<Key>, String> {
    if window.label() != crate::dash::LABEL {
        return Err("Only the dashboard writes a key this way.".into());
    }
    keep(&app, |s| write(s, key, tile.as_deref(), page))
}

fn write(s: &mut Settings, key: Key, tile: Option<&str>, page: Option<usize>) -> Result<(), String> {
    let new = key.id.is_empty();
    s.deck = tidy(written(std::mem::take(&mut s.deck), key)?, true)?;
    if let (true, Some(tile), Some(key)) = (new, tile, s.deck.last()) {
        dash::name_key(&mut s.dashboard.pages, tile, page, &key.id, |id| s.deck.iter().any(|k| k.id == id))?;
    }
    Ok(())
}

/// An id that has not been there before: a tile that is put back later must find its own key or
/// none, and never a newer one.
fn new_id(keys: &[Key]) -> String {
    loop {
        let mut b = [0u8; 7];
        if getrandom::fill(&mut b).is_err() {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            b.copy_from_slice(&t.to_le_bytes()[..7]);
        }
        let id = b.iter().fold("d".to_string(), |id, b| format!("{id}{b:02x}"));
        if !keys.iter().any(|k| k.id == id) {
            return id;
        }
    }
}
/// The list with one key set up anew, or with a new one at its end. Whether a key belongs to
/// one tile is not the page's to say.
fn written(mut keys: Vec<Key>, mut key: Key) -> Result<Vec<Key>, String> {
    if key.id.is_empty() {
        key.id = new_id(&keys);
        key.single = true;
        keys.push(key);
    } else {
        let k = keys.iter_mut().find(|k| k.id == key.id).ok_or("That key is no longer there.")?;
        key.single = k.single;
        *k = key;
    }
    Ok(keys)
}

/// Whether a mode would pause WSL, which the tray menu asks about first and a key cannot. While
/// it is not known yet whether WSL runs, it may.
fn asks_first(does: &str, offered: bool, running: Option<bool>, paused: bool) -> bool {
    does == "pause" && offered && running != Some(false) && !paused
}

/// What Ace Rig does from a key: one of the things `rig_can` lets through, and nothing else.
fn rig(app: &AppHandle, what: &str) -> Result<(), String> {
    match what.split_once(':') {
        None if what == "mute" => crate::quick::mute_other_way(),
        None if what == "lock" => crate::quick::lock(),
        // The key of the mode that is on turns it off.
        Some(("mode", id)) => {
            let (on, _) = crate::modes::short(app).ok_or("A mode is being turned on or off just now.")?;
            if on == id {
                return crate::modes::choose(app, "", "");
            }
            let st = app.state::<AppState>();
            let mode = st.settings.lock().unwrap().modes.iter().find(|m| m.id == id).cloned();
            if let Some(m) = mode.filter(|m| asks_first(&m.wsl, crate::pause::OFFERED, crate::wsl_known(&st), crate::modes::paused().is_some_and(|p| p.on))) {
                return Err(format!("{} pauses WSL. Turn it on from the tray menu, which asks first.", m.name));
            }
            crate::modes::choose(app, id, "")
        }
        Some(("power", mode)) => crate::quick::power_mode(app.clone(), mode.into()),
        Some(("plan", guid)) => crate::quick::power_plan(app, guid),
        _ => Err("That is not something Ace Rig does from a key.".into()),
    }
}

/// Whether this press may start or end a stream: only one of a key made for a tile of its own, on
/// the dashboard. A tile with many keys repeats one that is held down, which could be taken for
/// the second press that a stream waits for.
fn may_go_live(key: &Key, window: &str) -> bool {
    key.single && window == dash::LABEL
}

/// A key was pressed, on the dashboard or where it is set up. One that starts or ends a stream
/// answers its first press with what a second one will do; every other key answers nothing.
#[tauri::command(async)]
pub fn deck_press(app: AppHandle, window: WebviewWindow, id: String) -> Result<Option<crate::obs::Armed>, String> {
    crate::quick::from_our_controls(window.label())?;
    let key = saved(&app).into_iter().find(|k| k.id == id).ok_or("That key is no longer there.")?;
    if key.what.is_empty() {
        return Err("That key is not set up yet.".into());
    }
    match key.does.as_str() {
        "keys" => os::press(&shortcut(&key.what)?),
        "rig" => rig(&app, &key.what),
        "open" if !key.args.is_empty() => os::launch(&key.what, &key.args),
        "obs" if key.what.starts_with("stream:") && !may_go_live(&key, window.label()) => Err("Going live is for a key of its own on the dashboard.".into()),
        "obs" => return crate::obs::press(&app, &key.id, window.label(), &key.what),
        _ => os::open(&key.what),
    }
    .map(|()| None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(id: &str, name: &str, does: &str, what: &str) -> Key {
        Key { id: id.into(), name: name.into(), does: does.into(), what: what.into(), ..Key::default() }
    }

    #[test]
    fn reads_a_shortcut_in_the_order_its_keys_go_down() {
        assert_eq!(shortcut("Ctrl+Shift+Esc").unwrap(), [CTRL, SHIFT, 0x1B]);
        assert_eq!(shortcut(" win + d ").unwrap(), [WIN, b'D' as u16]);
        assert_eq!(shortcut("Alt+F4").unwrap(), [ALT, 0x73]);
        assert_eq!(shortcut("F24").unwrap(), [0x87]);
        assert_eq!(shortcut("PlayPause").unwrap(), [0xB3]);
        assert_eq!(shortcut("Win").unwrap(), [WIN]);
        assert_eq!(shortcut("Control+7").unwrap(), [CTRL, b'7' as u16]);
    }

    #[test]
    fn refuses_what_is_no_shortcut() {
        for bad in ["", "Ctrl+", "Ctrl+Bogus", "A+B", "A+Ctrl", "Ctrl+Ctrl+A", "F25", "F0", "Ctrl++"] {
            assert!(shortcut(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keeps_only_keys_that_are_whole() {
        let long = "x".repeat(401);
        let all = vec![k("k1", "  Task Manager  ", "keys", "Ctrl+Shift+Esc"), k("k1", "Same id", "open", "notepad"), k("", "No id", "open", "notepad"), k("k2", "Runs", "run", "format c:"), k("k3", "Long", "open", &long), k("k4", "Lines", "open", "a\nb"), k("k5", "Bad", "keys", "Ctrl+Nope"), k("k6", &"n".repeat(40), "open", ""), k("k/7", "Id", "open", "x")];
        let kept = tidy(all.clone(), false).unwrap();
        assert_eq!(kept.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["k1", "k6"]);
        assert_eq!((kept[0].name.as_str(), kept[1].name.len()), ("Task Manager", 24));
        // From the page where they are set up, what is wrong is said and nothing is kept.
        assert!(tidy(all, true).is_err());
        assert_eq!(tidy(vec![k("a", "Bad", "keys", "Ctrl+Nope")], true).unwrap_err(), "Bad: \"nope\" is not a key this knows.");
        assert_eq!(tidy((0..60).map(|i| k(&format!("k{i}"), "", "open", "x")).collect(), false).unwrap().len(), MOST);
    }

    #[test]
    fn a_settings_file_that_is_wrong_in_part_keeps_the_rest() {
        #[derive(Deserialize)]
        struct S {
            #[serde(deserialize_with = "lenient")]
            deck: Vec<Key>,
        }
        let s: S = serde_json::from_str(r#"{ "deck": [{ "id": "a", "name": "Notes", "does": "open", "what": "notepad" }, 7, { "id": "b" }, { "id": "c", "name": "X", "does": "keys", "what": "Win+E" }] }"#).unwrap();
        assert_eq!(s.deck.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        let s: S = serde_json::from_str(r#"{ "deck": "none" }"#).unwrap();
        assert!(s.deck.is_empty());
    }

    #[test]
    fn a_settings_file_from_before_keys_had_faces_reads_the_same_keys() {
        let old = serde_json::json!([{ "id": "a", "name": "Notes", "does": "open", "what": "notepad" }, { "id": "k2", "name": "", "does": "keys", "what": "Win+E" }, { "id": "k3", "name": "Later", "does": "open", "what": "" }]);
        assert_eq!(lenient(old).unwrap(), [k("a", "Notes", "open", "notepad"), k("k2", "", "keys", "Win+E"), k("k3", "Later", "open", "")]);
        let new = Key::default();
        assert_eq!((new.icon.as_str(), new.colour.as_str(), new.args.len(), new.single), ("", "", 0, false));
    }

    #[test]
    fn the_page_draws_the_icons_that_are_kept_and_no_others() {
        let page = include_str!("../../ui/dashkinds.js");
        let list = page.split_once("const DASH_KEY_ICONS = {").unwrap().1.split_once("};").unwrap().0;
        // The names are what is outside the quotes.
        let bare: String = list.split('\'').step_by(2).collect();
        let mut drawn: Vec<&str> = bare.split(',').map(|n| n.trim().trim_end_matches(':')).filter(|n| !n.is_empty()).collect();
        let mut kept = ICONS.to_vec();
        drawn.sort();
        kept.sort();
        assert_eq!(drawn, kept);
    }

    #[test]
    fn a_key_has_an_icon_there_is_and_a_colour_that_is_one() {
        let face = |icon: &str, colour: &str| Key { icon: icon.into(), colour: colour.into(), ..k("a", "", "open", "x") };
        let kept = tidy(vec![face("play", "#FF4FD8")], true).unwrap();
        assert_eq!((kept[0].icon.as_str(), kept[0].colour.as_str()), ("play", "#ff4fd8"));
        for (icon, colour) in [("skull", ""), ("", "red"), ("", "#fff"), ("", "#12345g"), ("", "#fffff;"), ("", "ffffff")] {
            assert!(tidy(vec![face(icon, colour)], true).is_err(), "{icon}{colour}");
            assert_eq!(tidy(vec![face(icon, colour)], false).unwrap(), [face("", "")], "{icon}{colour}");
        }
    }

    #[test]
    fn a_program_gets_a_few_plain_arguments_and_nothing_else_does() {
        let with = |does: &str, what: &str, args: &[&str]| Key { args: args.iter().map(|a| a.to_string()).collect(), ..k("a", "", does, what) };
        assert_eq!(tidy(vec![with("open", "x.exe", &["  --new window ", " ", "b"])], true).unwrap()[0].args, ["--new window", "b"]);
        let (long, most) = ("x".repeat(LONGEST_ARG), vec!["a"; MOST_ARGS]);
        assert!(tidy(vec![with("open", "x", &[&long])], true).is_ok() && tidy(vec![with("open", "x", &most)], true).is_ok());
        let (longer, more) = (format!("{long}x"), vec!["a"; MOST_ARGS + 1]);
        for bad in [vec![longer.as_str()], vec!["a\nb"], vec!["a\0b"], more] {
            assert!(tidy(vec![with("open", "x", &bad)], true).is_err());
            // Never kept with only some of them.
            assert!(tidy(vec![with("open", "x", &bad)], false).unwrap().is_empty());
        }
        for (does, what) in [("keys", "Win+E"), ("link", "https://a.example"), ("rig", "mute")] {
            assert!(tidy(vec![with(does, what, &["a", "b\n"])], true).unwrap()[0].args.is_empty(), "{does}");
        }
    }

    #[test]
    fn a_link_is_a_web_address_and_nothing_else() {
        for good in ["http://a.example", "https://a.example/b?c=d#e", " https://a.example "] {
            assert_eq!(tidy(vec![k("a", "", "link", good)], true).unwrap()[0].what, good.trim());
        }
        for bad in ["javascript:alert(1)", "file:///c:/x", "ftp://x", "https://", "http://", "https://a b", "https://a\tb", "a.example", "notepad"] {
            assert_eq!(tidy(vec![k("a", "Site", "link", bad)], true).unwrap_err(), "Site: A web address starts with http:// or https:// and has no spaces in it.", "{bad}");
            assert!(tidy(vec![k("a", "", "link", bad)], false).unwrap().is_empty(), "{bad}");
        }
    }

    #[test]
    fn ace_rig_does_only_what_is_easy_to_undo() {
        for good in ["mute", "lock", "mode:gaming", "mode:quiet", "power:efficiency", "power:balanced", "power:performance", "plan:381b4222-f694-41f0-9685-ff5bb260df2e", "plan:{381b4222-f694-41f0-9685-ff5bb260df2e}"] {
            assert!(tidy(vec![k("a", "", "rig", good)], true).is_ok(), "{good}");
        }
        let long = format!("mode:{}", "a".repeat(65));
        for bad in ["shutdown", "restart", "sleep", "signout", "mode:", "mode", "power:", "power:turbo", "plan:;rm", "plan:", "mode:a b", "mode:a:b", "mute:on", "lock:", "Mute", long.as_str()] {
            assert_eq!(tidy(vec![k("a", "", "rig", bad)], true).unwrap_err(), "A key: That is not something Ace Rig does from a key.", "{bad}");
            assert!(tidy(vec![k("a", "", "rig", bad)], false).unwrap().is_empty(), "{bad}");
        }
        // The modes there are all fit.
        assert!(crate::modes::defaults().iter().all(|m| rig_can(&format!("mode:{}", m.id))));
    }

    #[test]
    fn an_obs_key_says_something_obs_does() {
        for good in ["", "open", "stream:toggle", "record:start", "camera:stop", "replay:save", "scene:Desk: close", "mute:Mic", "unmute:Mic", " mutetoggle:Mic "] {
            assert_eq!(tidy(vec![k("a", "", "obs", good)], true).unwrap()[0].what, good.trim(), "{good}");
        }
        for bad in ["stream", "stream:now", "scene:", "scene: Desk", "ToggleRecord", "https://a.example"] {
            assert!(tidy(vec![k("a", "", "obs", bad)], true).unwrap_err().starts_with("A key: "), "{bad}");
            assert!(tidy(vec![k("a", "", "obs", bad)], false).unwrap().is_empty(), "{bad}");
        }
        let with = Key { args: vec!["x".into()], ..k("a", "", "obs", "open") };
        assert!(tidy(vec![with], true).unwrap()[0].args.is_empty());
    }

    #[test]
    fn only_a_key_of_its_own_on_the_dashboard_goes_live() {
        let key = |single: bool| Key { single, ..k("a", "", "obs", "stream:toggle") };
        assert!(may_go_live(&key(true), "dash"));
        assert!(!may_go_live(&key(false), "dash") && !may_go_live(&key(true), "main") && !may_go_live(&key(false), "main") && !may_go_live(&key(true), "popup"));
        // It is refused before OBS hears of it.
        let press = include_str!("deck.rs").split_once("pub fn deck_press(").unwrap().1;
        assert!(press.find("!may_go_live(&key, window.label()) => Err(").unwrap() < press.find("crate::obs::press(").unwrap());
    }

    #[test]
    fn keys_of_one_tile_have_a_limit_of_their_own_and_keep_their_place() {
        let one = |i: usize, single: bool| Key { single, ..k(&format!("{}{i}", if single { "d" } else { "k" }), "", "open", "x") };
        let full: Vec<Key> = (0..MOST_SINGLE).flat_map(|i| [Some(one(i, true)), (i < MOST).then(|| one(i, false))]).flatten().collect();
        assert_eq!(tidy(full.clone(), true).unwrap(), full);
        for (single, says) in [(true, "The dashboard has room for 160 keys made on it."), (false, "The dashboard keeps 48 keys at most.")] {
            let mut over = full.clone();
            over.push(one(999, single));
            assert_eq!(tidy(over.clone(), true).unwrap_err(), says);
            assert_eq!(tidy(over, false).unwrap(), full);
        }
    }

    #[test]
    fn the_main_window_never_touches_a_key_made_on_the_dashboard() {
        let single = |id: &str, what: &str| Key { single: true, ..k(id, "", "open", what) };
        let set = |had: &[Key], sent: Vec<Key>| tidy(merged(had.to_vec(), sent)?, true);
        let had = [single("d2", "x"), k("a", "One", "open", "x"), single("d1", "y")];
        // A list from before those keys were made, or an empty one, leaves them as they are.
        assert_eq!(set(&had, vec![k("b", "New", "open", "z"), k("a", "One", "open", "w")]).unwrap(), [k("b", "New", "open", "z"), k("a", "One", "open", "w"), had[0].clone(), had[2].clone()]);
        assert_eq!(set(&had, vec![]).unwrap(), [had[0].clone(), had[2].clone()]);
        // One it sends itself counts for nothing, whether it is there or not.
        assert_eq!(set(&had, vec![single("d1", "changed"), single("d9", "made up")]).unwrap(), [had[0].clone(), had[2].clone()]);
        assert_eq!(set(&had, vec![k("d1", "", "open", "taken")]).unwrap_err(), "That key was made on the dashboard and can only be changed there.");
        // Its limit is for its own keys only.
        let full: Vec<Key> = (0..MOST_SINGLE).map(|i| single(&format!("d{i}"), "x")).collect();
        let mine = |n: usize| (0..n).map(|i| k(&format!("k{i}"), "", "open", "x")).collect::<Vec<_>>();
        assert_eq!(set(&full, mine(MOST)).unwrap().len(), MOST + MOST_SINGLE);
        assert_eq!(set(&full, mine(MOST + 1)).unwrap_err(), "The dashboard keeps 48 keys at most.");
    }

    #[test]
    fn a_key_is_written_or_added_from_the_dashboard() {
        let had = vec![k("a", "One", "open", "x"), Key { single: true, ..k("d1", "Two", "open", "y") }];
        // A new one gets an id no other has, and is its tile's own whatever the page says.
        let more = written(had.clone(), k("", "Three", "keys", "Win+E")).unwrap();
        assert_eq!((&more[..2], &more[2]), (&had[..], &Key { single: true, ..k(&more[2].id, "Three", "keys", "Win+E") }));
        // One that is there keeps its place and what it belongs to.
        let one = written(had.clone(), Key { single: true, ..k("a", "New", "open", "z") }).unwrap();
        assert_eq!(one, [k("a", "New", "open", "z"), had[1].clone()]);
        assert!(written(had.clone(), k("d1", "New", "open", "z")).unwrap()[1].single);
        assert_eq!(written(had, k("gone", "", "open", "")).unwrap_err(), "That key is no longer there.");
    }

    #[test]
    fn the_id_of_a_new_key_never_comes_round_again() {
        let mut had: Vec<Key> = Vec::new();
        for _ in 0..500 {
            // Every key goes again at once, so nothing but the id itself keeps them apart.
            let id = written(Vec::new(), k("", "", "open", "x")).unwrap()[0].id.clone();
            assert!(id.len() == 15 && id.starts_with('d') && id.chars().all(|c| c.is_ascii_alphanumeric()), "{id}");
            assert!(!had.iter().any(|h| h.id == id));
            had.push(k(&id, "", "open", "x"));
        }
        assert!(tidy(had.into_iter().take(MOST).collect(), true).is_ok());
    }

    fn with_tiles(pages: serde_json::Value) -> Settings {
        let mut s = Settings::default();
        s.dashboard.pages = dash::pages(&pages).unwrap();
        s
    }

    #[test]
    fn a_new_key_and_the_tile_it_is_for_are_written_together() {
        let mut s = with_tiles(serde_json::json!([{ "tiles": [{ "id": "clock", "kind": "clock" }, { "id": "key", "kind": "key" }] }]));
        write(&mut s, k("", "One", "open", "x"), Some("key"), None).unwrap();
        let id = s.deck[0].id.clone();
        assert_eq!((s.dashboard.pages[0].tiles[1].options["key"].as_str(), s.deck[0].single), (Some(id.as_str()), true));
        // The layout keeps it, and nothing prunes the key.
        assert_eq!(s.dashboard.clone().tidy().pages[0].tiles[1].options["key"], id.as_str());
        assert_eq!(without_unused(s.deck.clone(), &dash::named_keys(&s.dashboard.pages)), s.deck);
        // Setting up a key that is there leaves the tiles alone, whatever tile is named.
        let pages = s.dashboard.pages.clone();
        write(&mut s, k(&id, "New name", "open", "y"), Some("gone"), None).unwrap();
        assert_eq!((s.deck.len(), s.deck[0].name.as_str(), &s.dashboard.pages), (1, "New name", &pages));
        // No such tile, or one of another kind.
        for (tile, page) in [("gone", None), ("clock", None), ("key", Some(1)), ("key", Some(9))] {
            assert_eq!(write(&mut s.clone(), k("", "", "open", "x"), Some(tile), page).unwrap_err(), "That tile is no longer there.", "{tile}");
        }
        // The change is made on a copy, and only what was written takes the place of what was there.
        let text = include_str!("deck.rs");
        let keep = text.split_once("fn keep(").unwrap().1;
        let at = |t: &str| keep.find(t).unwrap();
        assert!(at("let mut next = s.clone();") < at("change(&mut next)?;") && at("change(&mut next)?;") < at("store_settings(&next)?;") && at("store_settings(&next)?;") < at("replace(&mut *s, next)"));
    }

    #[test]
    fn a_key_goes_to_the_right_one_of_two_tiles_with_the_same_id() {
        let mut s = with_tiles(serde_json::json!([{ "tiles": [{ "id": "key", "kind": "key" }] }, { "tiles": [{ "id": "key", "kind": "key" }] }]));
        assert_eq!(write(&mut s.clone(), k("", "", "open", "x"), Some("key"), None).unwrap_err(), "Two pages have a tile like that, so the key was not kept. Say which page it is on.");
        write(&mut s, k("", "", "open", "x"), Some("key"), Some(1)).unwrap();
        assert!(s.dashboard.pages[0].tiles[0].options.is_empty());
        assert_eq!(s.dashboard.pages[1].tiles[0].options["key"], s.deck[0].id.as_str());
        // Now only one of them has no key, so that is the one.
        write(&mut s, k("", "", "open", "y"), Some("key"), None).unwrap();
        assert_eq!(s.dashboard.pages[0].tiles[0].options["key"], s.deck[1].id.as_str());
        assert_eq!(s.dashboard.pages[1].tiles[0].options["key"], s.deck[0].id.as_str());
    }

    #[test]
    fn a_mode_that_would_pause_wsl_is_not_turned_on_from_a_key() {
        assert!(asks_first("pause", true, Some(true), false) && asks_first("pause", true, None, false));
        assert!(!asks_first("pause", true, Some(false), false) && !asks_first("pause", true, Some(true), true) && !asks_first("pause", false, Some(true), false));
        assert!(!asks_first("profile", true, Some(true), false) && !asks_first("", true, Some(true), false));
        let rig = include_str!("deck.rs").split_once("fn rig(").unwrap().1;
        assert!(rig.find("asks_first(").unwrap() < rig.find("crate::modes::choose(app, id, \"\")").unwrap());
    }

    #[test]
    fn a_program_is_found_as_the_run_box_finds_it() {
        let path = |n: &str| (n == "cmd" || n == "cmd.exe").then(|| r"C:\Windows\System32\cmd.exe".to_string());
        let apps = |n: &str| ["chrome.exe", "paint.net.exe"].contains(&n).then(|| format!(r"C:\Apps\{n}"));
        let find = |what: &str| program(what, path, apps);
        assert_eq!(find("cmd").unwrap(), r"C:\Windows\System32\cmd.exe");
        assert_eq!((find("chrome").unwrap(), find("chrome.exe").unwrap(), find("paint.net").unwrap()), (r"C:\Apps\chrome.exe".into(), r"C:\Apps\chrome.exe".into(), r"C:\Apps\paint.net.exe".to_string()));
        // One with its folder is taken as it is, without the quotes of a copied path.
        assert_eq!(find("\"C:\\My Apps\\x.exe\"").unwrap(), r"C:\My Apps\x.exe");
        assert_eq!((unquoted("\"\"a\"\""), unquoted("\"a"), unquoted("\"")), ("\"a\"", "\"a", "\""));
        for none in ["nothing", "", "\"\""] {
            assert_eq!(find(none).unwrap_err(), "Windows cannot find that program.", "{none}");
        }
    }

    #[test]
    fn the_registry_says_where_a_program_is_the_users_part_first() {
        use crate::reg::{fake::Fake, Data, Root};
        let r = Fake::default();
        let key = |exe: &str| format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
        r.put(Root::Machine, &key("a.exe"), "", Data::Text(r"C:\pc\a.exe".into()));
        r.put(Root::Machine, &key("b.exe"), "", Data::Text("\"C:\\pc b\\b.exe\"".into()));
        r.put(Root::User, &key("b.exe"), "", Data::Text(String::new()));
        r.put(Root::Machine, &key("c.exe"), "", Data::Text(r"C:\pc\c.exe".into()));
        r.put(Root::User, &key("c.exe"), "", Data::Text(r"C:\mine\c.exe".into()));
        r.put(Root::User, &key("d.exe"), "Path", Data::Text(r"C:\only a folder".into()));
        r.put(Root::Machine, &key("e.exe"), "", Data::Expand(r"%no such name%\e.exe".into()));
        let found = |exe: &str| app_path(&r, exe);
        assert_eq!((found("a.exe").as_deref(), found("b.exe").as_deref(), found("c.exe").as_deref()), (Some(r"C:\pc\a.exe"), Some(r"C:\pc b\b.exe"), Some(r"C:\mine\c.exe")));
        assert_eq!((found("d.exe"), found("nothing.exe"), found("e.exe").as_deref()), (None, None, Some(r"%no such name%\e.exe")));
    }
    #[test]
    fn a_batch_file_gets_no_arguments() {
        let hidden = |_: &str| Some(r"C:\Apps\tool.CMD".to_string());
        for bad in ["x.bat", r"C:\x\Y.CMD", "\"C:\\x y\\z.bat\"", r"C:\x\y.bat. .", "tool"] {
            assert_eq!(program(bad, hidden, |_| None).unwrap_err(), "A batch file cannot be given arguments from a key.", "{bad}");
        }
        assert_eq!(program("tool", |_| None, hidden).unwrap_err(), "A batch file cannot be given arguments from a key.");
        assert!(!batch(r"C:\x.bat\y.exe") && !batch("combat"));
    }

    #[test]
    fn only_keys_made_for_a_tile_go_with_it() {
        let one = |id: &str, single: bool| Key { single, ..k(id, "", "open", "x") };
        let left = without_unused(vec![one("d1", true), one("a", false), one("d2", true), one("b", false)], &["d2".into(), "b".into(), "gone".into()]);
        assert_eq!(left, [one("a", false), one("d2", true), one("b", false)]);
    }

    #[cfg(windows)]
    #[test]
    fn a_program_starts_with_arguments_and_a_missing_one_is_said_plainly() {
        let args: Vec<String> = ["/c", "exit", "0"].map(String::from).to_vec();
        assert_eq!(os::launch("cmd.exe", &args), Ok(()));
        let whole = format!(r"{}\System32\cmd.exe", std::env::var("SystemRoot").unwrap());
        assert_eq!(os::launch(&whole, &args), Ok(()));
        // By its bare name, and in the quotes of a copied path.
        assert_eq!(os::launch("cmd", &args), Ok(()));
        assert_eq!(os::launch(&format!("\"{whole}\""), &args), Ok(()));
        for missing in [r"C:\no such folder\nothing.exe", r"C:\Windows\no-such-program.exe", "no-such-program.exe"] {
            assert_eq!(os::launch(missing, &args).unwrap_err(), "Windows cannot find that program.", "{missing}");
        }
    }

    /// By hand: `cargo test --lib deck -- --ignored`. F13 is on no keyboard here and nothing
    /// listens for it, so Windows takes the press and nothing happens.
    #[test]
    #[ignore]
    fn windows_takes_a_key_that_nothing_listens_for() {
        os::press(&shortcut("F13").unwrap()).unwrap();
        os::press(&shortcut("Shift+F13").unwrap()).unwrap();
    }

    #[test]
    fn only_the_main_window_sets_keys_and_a_press_names_no_command() {
        let text = include_str!("deck.rs");
        let set = text.split_once("pub fn deck_set(").unwrap().1;
        assert!(set[..set.find("tidy(").unwrap()].contains("crate::only_main(&window)?;"));
        let press = text.split_once("pub fn deck_press(").unwrap().1;
        let head = &press[..press.find(')').unwrap()];
        assert!(head.contains("id: String") && !head.contains("what"));
        assert!(press[..press.find("saved(").unwrap()].contains("from_our_controls(window.label())?;"));
        // The dashboard writes one key at a time, and no other window writes that way.
        let write = text.split_once("pub fn deck_write(").unwrap().1;
        assert!(write.split_once('{').unwrap().1.trim_start().starts_with("if window.label() != crate::dash::LABEL {"));
        assert!(write[..write.find(')').unwrap()].ends_with("key: Key, tile: Option<String>, page: Option<usize>"));
        // A window that saves its other settings has an old copy of the keys, and of the rest of the
        // dashboard's, which is not kept.
        let save = include_str!("lib.rs").split_once("fn save_settings(").unwrap().1;
        for own in ["deck", "notes", "dash_look", "dash_themes", "assist"] {
            assert!(save[..save.find("store_settings(").unwrap()].contains(&format!("s.{own} = now.{own}.clone();")), "{own}");
        }
    }

    /// What a model answers may never press a key of the user's or set one up.
    #[test]
    fn nothing_an_assistant_says_reaches_the_keys() {
        for (file, text) in [("assist.rs", include_str!("assist.rs")), ("chat.rs", include_str!("chat.rs"))] {
            for name in ["deck::press", "deck::rig", "deck_write", "deck_set", "deck_press"] {
                assert!(!text.contains(name), "{name} in {file}");
            }
        }
    }
}
